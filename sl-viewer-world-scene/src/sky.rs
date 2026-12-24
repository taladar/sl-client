//! Atmospheric sky rendering (P22.2): render the Second Life sky dome from the
//! region's Extended-Environment (EEP) settings and drive the scene's sun / moon
//! light from the same sky.
//!
//! The heavy lifting is a faithful port of the reference viewer's deferred sky
//! shaders ([`SkyMaterial`] / `sky.wesl`, `LLVOSky` / `class1/deferred/skyV.glsl`
//! + `skyF.glsl`). This module drives that material:
//!
//! - `setup_sky` spawns a large inward-facing dome carrying the sky material,
//!   plus the scene's single directional light (the sun / moon);
//! - `center_sky_on_camera` keeps the dome centred on the camera every frame so
//!   the atmosphere always surrounds the viewpoint;
//! - `drive_sky` selects the active `SkySettings` for the camera's altitude
//!   (the reference `LLEnvironment::calculateSkyTrackForAltitude`), computes the
//!   sun / moon direction and the scene light + ambient the way
//!   `LLSettingsSky::calculateLightSettings` does, and folds them into the sky
//!   material, the directional light, and the ambient light. It also fetches the
//!   sky's rainbow / halo textures **boosted** through the shared texture manager;
//! - `apply_sky_textures` swaps each decoded sky texture into the material.
//!
//! On top of the dome it renders the **sun and moon discs** (P22.3), textured
//! billboards at the computed sun / moon directions (the reference
//! `LLDrawPoolWLSky::renderHeavenlyBodies` / `sunDiscV/F.glsl` + `moonV/F.glsl`):
//!
//! - `setup_sun_moon_discs` spawns the two billboard entities (a shared unit
//!   quad + a [`SunDiscMaterial`] each) and registers `DiscState`;
//! - `drive_sun_moon_discs` aims, scales, colours, and shows / hides each disc
//!   for the active sky frame, and fetches its sun / moon textures **boosted**;
//! - `apply_disc_textures` swaps each decoded disc texture into its material.
//!
//! It also renders the **star field** (P22.5), a sphere of small camera-facing
//! quads that fade in at night with the sky frame's `star_brightness` (the
//! reference `LLDrawPoolWLSky::renderStarsDeferred` / `LLVOWLSky::drawStars`):
//!
//! - `setup_stars` builds the 1000-star quad mesh and spawns it with a
//!   [`StarMaterial`] (initially hidden) and registers `StarState`;
//! - `drive_stars` centres and slowly rotates the field on the camera, folds
//!   `star_brightness` and the twinkle time into the material, shows / hides the
//!   field for the active sky frame, and fetches its bloom texture **boosted**;
//! - `apply_star_textures` swaps the decoded bloom texture into the material.
//!
//! Every frame the sky, discs, clouds, and stars pull the **blended**
//! `SkySettings` for the current region time
//! (`EnvironmentSettings::blended_sky_settings`) — the smooth interpolation
//! between the two day-cycle keyframes bounding the moment (P22.6), so the
//! atmosphere and the sun / moon animate continuously through the day rather
//! than snapping between keyframes.
//!
//! The moment they pull it for is `day_position`, which quantises the day to
//! `DAY_POSITION_STEPS` sampling cells. That is what every write-on-change
//! guard in the scene rests on: those guards are float equality on values
//! derived from the sky frame, so a position that advanced with the wall clock
//! made each of them miss on every single frame — including the surface-lighting
//! texture, which would then have re-uploaded every frame (and, when the
//! terrain still carried the sky in its material, re-prepared every region's
//! terrain material forever). The cell is finer than the shadow-caster direction snap,
//! so nothing visible steps that was not already stepping.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::asset::RenderAssetUsages;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder, NotShadowCaster};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sl_client_bevy::{
    CloudMaterial, CloudParams, Color as SlColor, ColorAlpha, Glow, SkyLighting, SkyLightingMode,
    SkyMaterial, SkyParams, SkySettings, StarMaterial, StarParams, SunDiscMaterial, SunDiscParams,
    TextureKey, TextureUpload, upload_decoded, write_sky_lighting,
};

use crate::environment::EnvironmentState;
use crate::render_overrides::{RenderOverrides, SkyOverrides};
use crate::transparency::SkyBackdrop;
use sl_viewer_kit::coords::sl_to_bevy_object_rotation;
use sl_viewer_kit::probe_layers::{
    environment_render_layers, mirror_sun_render_layers, scene_sun_render_layers,
};
use sl_viewer_world_api::{DecodedTextures, SKY_BOOST_PRIORITY, ViewerCamera, WorldPhase};
use sl_viewer_world_objects::textures::{TextureDecoded, TextureManager};

/// The sky stack's own scheduling: the dome, the sun / moon discs, the cloud
/// layer and the star field, spawned at `Startup` and driven every frame.
///
/// Everything that must see the finished viewpoint orders itself against
/// [`WorldPhase::CameraPositioned`] rather than naming the system that writes
/// it — which is what lets the sky live below the camera that drives it, and
/// lets the dome / disc / cloud / star markers and their state resources stay
/// private to this crate.
#[derive(Debug, Default)]
pub struct SkyPlugin;

impl Plugin for SkyPlugin {
    fn build(&self, app: &mut App) {
        // The ambient before any sky resolves, stated rather than left at Bevy's
        // default 80 nits: this crate's lighting model is that the reflection probe
        // supplies the ambient (`probes::probe_ambient_scale`), so a world with no
        // sky yet — between login and the first `EnvironmentSettings`, or in a
        // region whose environment never arrives — must not flash a flat fill the
        // sky would then take away. `drive_sky` owns the value from its first frame.
        app.insert_resource(GlobalAmbientLight {
            brightness: 0.0,
            ..default()
        })
        .init_resource::<RenderOverrides>()
        .add_systems(
            Startup,
            (setup_sky, setup_sun_moon_discs, setup_clouds, setup_stars),
        )
        .add_systems(
            Update,
            (
                // Keep the dome centred on the camera, then fold the region
                // environment + camera altitude into the sky material, the sun /
                // moon directional light, and the ambient light, and swap each
                // decoded sky overlay texture into the material.
                center_sky_on_camera.after(WorldPhase::CameraPositioned),
                drive_sky.after(WorldPhase::CameraPositioned),
                apply_sky_textures,
                // Sun / moon discs (P22.3): aim and colour the billboards from the
                // same active sky frame, then swap each decoded disc texture in.
                drive_sun_moon_discs.after(WorldPhase::CameraPositioned),
                apply_disc_textures,
                // Cloud layer (P22.4): fold the same active sky frame into the
                // cloud material, accumulate the scroll, and swap in the noise.
                // After the dome's own writes, whose inputs it mirrors.
                drive_clouds
                    .after(WorldPhase::CameraPositioned)
                    .after(drive_sky)
                    .after(apply_sky_textures),
                apply_cloud_textures,
                // Star field (P22.5): centre / rotate the field on the camera,
                // fade it in with `star_brightness`, and swap in the bloom.
                // After the dome's own writes, whose inputs it mirrors.
                drive_stars
                    .after(WorldPhase::CameraPositioned)
                    .after(drive_sky)
                    .after(apply_sky_textures),
                apply_star_textures,
            ),
        );
    }
}

/// The radius of the sky dome, in metres. The dome's *depth* is forced to the far
/// clip plane by `sky.wesl` (a skybox backdrop, occluded by real geometry at any
/// altitude), so this radius only needs to enclose the camera and stay comfortably
/// within the camera's far plane (4096 m) so the sphere is never frustum-culled.
pub const SKY_DOME_RADIUS: f32 = 3000.0;

/// The scene directional light's illuminance (lux). Held constant; the sky's
/// computed sun / moon diffuse colour carries the day↔night brightness change
/// (a night moon diffuse is a fraction of the daytime sun diffuse), so the light
/// dims naturally as the colour darkens without re-scaling the illuminance.
pub const SCENE_LIGHT_ILLUMINANCE: f32 = 10_000.0;

/// Maps the sky's ambient colour luminance to the Bevy ambient-light brightness
/// (lux). The reference default ambient (`0.25` grey) lands at a soft fill.
const AMBIENT_BRIGHTNESS_SCALE: f32 = 400.0;

/// The [`GlobalAmbientLight`] a sky's total ambient asks for: its luminance sets the
/// fill strength, its (normalised) hue the tint, and `probe_scale`
/// ([`crate::probes::probe_ambient_scale`]) says how much of that flat fill survives
/// once the reflection probe is supplying image-based ambient of its own.
///
/// The probe suppression belongs *here*, in the absolute value the sky writes, and
/// not in a later system that multiplies the resource down: an attenuation applied
/// to whatever the resource holds compounds every frame the sky does not rewrite it
/// (`drive_sky` early-returns whenever no sky frame resolves), and it also makes the
/// caller's write-on-change guard compare the sky's value against a scaled one, so
/// the guard misses and the resource is dirty every frame. Neither showed while the
/// scale sat at its idempotent `0.0` default.
pub(crate) fn sky_ambient_light(ambient: [f32; 3], probe_scale: f32) -> (Color, f32) {
    let luminance = 0.2126 * ambient[0] + 0.7152 * ambient[1] + 0.0722 * ambient[2];
    let peak = ambient[0].max(ambient[1]).max(ambient[2]).max(1.0e-4);
    let color = Color::linear_rgb(ambient[0] / peak, ambient[1] / peak, ambient[2] / peak);
    (color, luminance * AMBIENT_BRIGHTNESS_SCALE * probe_scale)
}

/// Cascaded-shadow-map coverage for the scene sun / moon (P24.1). Tuned to a
/// Second Life region's scale (256 m): the last cascade reaches to a region's
/// diagonal (~362 m) so an avatar's shadow, nearby prims, and terrain relief all
/// receive the sun, while the first (near) cascade is kept tight so avatar-close
/// detail gets most of the shadow-map resolution. The reference
/// `LLPipeline::renderShadow` uses four split sun cascades likewise.
///
/// The app's overrides may pin another count
/// ([`ShadowOverrides::cascades`](crate::render_overrides::ShadowOverrides)),
/// which `setup_sky` and the shadow preference's apply system honour.
#[must_use]
pub fn shadow_cascades() -> CascadeShadowConfig {
    shadow_cascades_for(4)
}

/// `shadow_cascades` with an explicit cascade count (clamped `1..=4`): the
/// builder body shared by the spawn-time default above and the
/// `RenderShadowCascades` preference applier, which rebuilds the sun's
/// [`CascadeShadowConfig`] when the stored count changes.
#[must_use]
pub fn shadow_cascades_for(count: usize) -> CascadeShadowConfig {
    CascadeShadowConfigBuilder {
        num_cascades: count.clamp(1, 4),
        // The camera can push right up to an avatar's face (2 cm near plane), so
        // start the near cascade close.
        minimum_distance: 0.1,
        // A region diagonal — beyond this, distant relief goes unshadowed.
        maximum_distance: 384.0,
        // Keep the near cascade tight so avatar-close geometry is crisp.
        first_cascade_far_bound: 24.0,
        overlap_proportion: 0.2,
    }
    .build()
}

/// The directional shadow map's resolution (`DirectionalLightShadowMap.size`, set
/// to 4096 in `main`). The shadow-direction snap step is derived from it so a
/// direction step never moves a shadow by more than ~one texel on any cascade.
const SHADOW_MAP_SIZE: f32 = 4096.0;

/// Snap a shadow-caster light direction to a stable angular grid (R20).
///
/// Bevy's cascaded shadow maps already texel-snap the cascade origin, but that
/// only stabilises the shadow while the light *direction* is fixed. The real-time
/// day cycle rotates the sun a hair every frame, rotating the light-space texel
/// grid and making the ground shadows shimmer / oscillate. Rounding the direction
/// components to a grid and re-normalising holds the direction **bit-identical**
/// across the frames whose true direction falls in the same cell, so the shadow
/// sits perfectly still, and a step to the next cell changes the unit direction by
/// at most the grid step — which, for a receiver at distance `R`, moves its shadow
/// by at most `R · step`. Choosing the step as `1 / shadow_map_size` keeps that
/// bounded to ~one shadow-map texel on every cascade (a cascade's texel is its
/// diameter / size, and the receiver distance scales with the diameter), so each
/// step is imperceptible while the continuous shimmer is gone.
///
/// Component-rounding + re-normalise is used rather than snapping spherical angles
/// so it stays well-behaved when the sun passes near the zenith (where an azimuth
/// is ill-defined).
fn snap_shadow_direction(direction: Vec3) -> Vec3 {
    let step = 1.0 / SHADOW_MAP_SIZE;
    let snapped = Vec3::new(
        (direction.x / step).round() * step,
        (direction.y / step).round() * step,
        (direction.z / step).round() * step,
    );
    // Re-normalise so it stays a unit direction; fall back to the input if the
    // rounding collapsed it to zero (only possible for a near-zero input, which a
    // light direction never is).
    snapped.try_normalize().unwrap_or(direction)
}

/// The reference `LLSettingsSky::calculateLightSettings` `LIMIT` floor on the
/// light's up component, so the altitude attenuation term stays finite.
const LIGHT_UP_LIMIT: f32 = f32::EPSILON * 8.0;

/// The distance, in metres, at which the sun / moon disc billboards are placed
/// from the camera. Unlike the sky / cloud / star domes (whose depth is forced to
/// the far clip plane), the discs keep their real world-space depth, so at 2000 m
/// they depth-test in front of the far-plane sky backdrop and the star field (a
/// disc occludes the stars behind it) while still sitting inside the camera's far
/// plane. The disc angular size is independent of this distance (the half-extent
/// scales with it), so it only fixes where the billboard sits relative to the dome.
pub(crate) const DISC_DISTANCE: f32 = 2000.0;

/// The reference `HEAVENLY_BODY_FACTOR` (`llvosky.h`): the disc half-extent is
/// `sun_scale * distance * HEAVENLY_BODY_FACTOR * disk_radius`, so a unit-scale
/// disc subtends `HEAVENLY_BODY_FACTOR * disk_radius` radians (half-angle).
const HEAVENLY_BODY_FACTOR: f32 = 0.1;

/// The reference sun-disc radius (`SUN_DISK_RADIUS`, `llvosky.cpp`).
pub const SUN_DISK_RADIUS: f32 = 0.5;

/// The reference moon-disc radius (`MOON_DISK_RADIUS = SUN_DISK_RADIUS * 0.9`).
pub const MOON_DISK_RADIUS: f32 = 0.45;

/// The radius of the cloud dome, in metres — the reference `LLSettingsSky::
/// DOME_RADIUS`. The cloud layer's *depth* is forced to the far clip plane by
/// `clouds.wesl` (a skybox backdrop), so this large radius does not need to fit
/// inside the camera far plane; it sets the directional layout and the lighting
/// ray length (`rel_pos_len`) to match the reference.
pub(crate) const CLOUD_DOME_RADIUS: f32 = 15000.0;

/// The fraction of [`CLOUD_DOME_RADIUS`] the camera sits *above* the dome centre —
/// the reference `LLSettingsSky::DOME_OFFSET` (`getCamHeight = dome_offset ×
/// dome_radius`). The reference renders the dome with the camera this high inside
/// it, so the shallow `[0, π/8]` zenith cap ([`calc_cloud_phi`]) wraps down to fill
/// the whole visible sky rather than a small overhead circle. The viewer bakes
/// this offset into the dome vertices so the camera-centred dome entity places the
/// cap the same way.
const CLOUD_DOME_OFFSET: f32 = 0.96;

/// The number of stacks (rings from the zenith to the dome edge) in the cloud
/// dome, mirroring the reference `LLVOWLSky` sky-dome tessellation
/// (`getNumStacks`, `WLSkyDetail`). The stacks are distributed by
/// [`calc_cloud_phi`] over the reference's `[0, π/8]` zenith cap.
///
/// The count is not cosmetic. The reference evaluates the clouds' altitude fade
/// per *vertex* and interpolates it, so the band over which clouds fade out at
/// the horizon is one stack high — and `clouds.wesl` does the same. `96` is the
/// feature table's value for every graphics class but the top one (`128`);
/// `settings.xml`'s bare default of `64` is overwritten by the table on first
/// run, so it is not what a reference viewer actually draws with.
const CLOUD_DOME_STACKS: usize = 96;

/// The number of slices (segments around the dome) in the cloud dome, matching the
/// reference `getNumSlices` = `2 × getNumStacks`.
const CLOUD_DOME_SLICES: usize = 192;

/// The reference cloud-scroll accumulation divisor (`LLEnvironment::
/// updateCloudScroll`): the scroll delta grows by `dt * cloud_scroll_rate / 100`
/// each frame.
const CLOUD_SCROLL_DIVISOR: f32 = 100.0;

/// How often [`drive_clouds`] re-anchors the GPU-integrated cloud scroll while a
/// rate is active. `clouds.wesl` unwinds its hourly-wrapping `globals.time`
/// across **one** wrap (the face_material pattern), so the anchor must be
/// refreshed well within an hour; half the wrap period leaves ample margin, at
/// one material re-prepare per half hour.
const CLOUD_SCROLL_REANCHOR_SECS: f32 = 1800.0;

/// The number of stars in the field (the reference `LLVOWLSky::getStarsNumVerts`).
const STAR_COUNT: usize = 1000;

/// The radius of the star sphere, in metres, at which the star quads sit for
/// screen projection. Their *depth* is forced to the far clip plane by `stars.wesl`
/// (a skybox backdrop, occluded by real geometry at any altitude), so this radius
/// only sets the directional layout and — with `REFERENCE_DOME_RADIUS` — the
/// per-star screen size; it is kept well inside the camera's 4096 m far plane so
/// the sphere is not frustum-culled.
pub const STAR_DOME_RADIUS: f32 = 2900.0;

/// The reference sky-dome radius (`LLSettingsSky::DOME_RADIUS`), at which the
/// reference sizes the star quads (`sc = 16 + frand * 20`). Our field sits at the
/// much smaller [`STAR_DOME_RADIUS`] for screen projection, so the per-star size is
/// scaled by `STAR_DOME_RADIUS / REFERENCE_DOME_RADIUS` to keep the same *angular*
/// size the reference draws — otherwise the stars look ~5× too large.
const REFERENCE_DOME_RADIUS: f32 = 15000.0;

/// The reference star-brightness → `custom_alpha` divisor
/// (`renderStarsDeferred`: `getStarBrightness() / 500`).
const STAR_BRIGHTNESS_DIVISOR: f32 = 500.0;

/// Below this `custom_alpha` the reference skips the star pass entirely
/// (`renderStarsDeferred`); the viewer hides the field instead.
const STAR_ALPHA_THRESHOLD: f32 = 0.001;

/// The reference slow star-field rotation rate, about the up axis
/// (`renderStarsDeferred`: `rotatef(gFrameTimeSeconds * 0.01, …)`). `glRotatef`
/// takes *degrees*, so this is degrees per second — a very slow drift (a full turn
/// takes ~10 hours); it is converted to radians at use.
const STAR_ROTATION_RATE_DEG: f32 = 0.01;

/// The quantisation step for the star-field rotation, in degrees: the [`drive_stars`]
/// Transform write rounds the [`STAR_ROTATION_RATE_DEG`] drift down to this grid
/// (one step every ~5 s) so the Transform settles between steps instead of being
/// marked changed every frame; 0.05° of star-field yaw is imperceptible.
/// (The reference twinkle-time scale — `sStarTime = getElapsedSeconds() * 0.5` —
/// now lives in `stars.wesl` as `STAR_TIME_SCALE`, applied to `globals.time`.)
const STAR_ROTATION_STEP_DEG: f32 = 0.05;

/// The seed for the deterministic star-placement PRNG, so the star field is
/// identical across runs (the reference seeds from the global `ll_frand`).
const STAR_RNG_SEED: u64 = 0x5142_4152_5354_4152;

/// Marks the sky-dome entity so [`center_sky_on_camera`] can follow the camera.
#[derive(Debug, Component)]
pub(crate) struct SkyDome;

/// Marks the scene's sun / moon directional light so `drive_sky` can aim and
/// colour it from the sky.
#[derive(Debug, Component)]
pub struct SceneSun;

/// Marks the **shadow-free mirror sun** — a second directional light that copies
/// [`SceneSun`]'s direction and colour every frame but casts **no** shadows and
/// sits on the reflection-probe render layers only
/// ([`mirror_sun_render_layers`]).
///
/// It exists so reflection-probe capture cameras (which render the probe layers,
/// not the main layer) are still lit by the sun without Bevy building — and, each
/// capture cycle, re-specializing — a full set of sun shadow cascades for every
/// capture camera, which was the periodic frame-stall this split removes
/// (viewer-perf-pipeline-specialization-stalls). The real [`SceneSun`] stays on
/// the main layer with shadows on, so the main view is unchanged.
#[derive(Debug, Component)]
pub(crate) struct SceneSunMirror;

/// The viewer's sky-render state: the shared sky material and the decoded /
/// requested rainbow / halo overlay textures.
#[derive(Debug, Resource)]
pub(crate) struct SkyState {
    /// The single sky-dome material, updated each frame by [`drive_sky`].
    material: Handle<SkyMaterial>,
    /// The texture id currently requested for the rainbow overlay (from the active
    /// sky frame, or the built-in [`sl_client_bevy::DEFAULT_RAINBOW_TEXTURE`]).
    rainbow_key: Option<TextureKey>,
    /// The texture id currently requested for the halo overlay.
    halo_key: Option<TextureKey>,
}

/// Marks the sun-disc billboard entity so [`drive_sun_moon_discs`] can aim it.
#[derive(Debug, Component)]
pub(crate) struct SunDisc;

/// Marks the moon-disc billboard entity so [`drive_sun_moon_discs`] can aim it.
#[derive(Debug, Component)]
pub(crate) struct MoonDisc;

/// The viewer's sun / moon disc state: the two disc materials and the disc
/// textures currently requested for them.
#[derive(Debug, Resource)]
pub(crate) struct DiscState {
    /// The sun-disc material, updated each frame by [`drive_sun_moon_discs`].
    sun_material: Handle<SunDiscMaterial>,
    /// The moon-disc material.
    moon_material: Handle<SunDiscMaterial>,
    /// The texture id currently requested for the sun disc — the active sky
    /// frame's; `None` while the frame names none, which draws no disc.
    sun_key: Option<TextureKey>,
    /// The texture id currently requested for the moon disc.
    moon_key: Option<TextureKey>,
}

/// Marks the cloud-dome entity so [`center_sky_on_camera`] can follow the camera.
#[derive(Debug, Component)]
pub(crate) struct CloudDome;

/// The viewer's cloud-layer state: the cloud material, the requested cloud-noise
/// texture, and the accumulated scroll offset.
#[derive(Debug, Resource)]
pub(crate) struct CloudState {
    /// The single cloud-dome material, updated each frame by [`drive_clouds`].
    material: Handle<CloudMaterial>,
    /// The texture id currently requested for the cloud noise — the active sky
    /// frame's; `None` while the frame names none, which hides the clouds.
    cloud_key: Option<TextureKey>,
    /// The current scroll rate, in offset units per second (the sky frame's
    /// `cloud_scroll_rate` over the reference divisor) — the value uploaded as
    /// `CloudParams::scroll_rate`. The scroll itself (the reference
    /// `LLEnvironment::mCloudScrollDelta`) is integrated **GPU-side** from
    /// `globals.time`, so a steadily drifting layer never dirties the material;
    /// the CPU only re-anchors on a rate change (or before the shader clock's
    /// hourly wrap could double-wrap).
    scroll_rate: Vec2,
    /// The accumulated scroll offset at the anchor (uploaded as
    /// `CloudParams::scroll_base`). Persists across sky-frame changes, like the
    /// reference; reset to zero when the rate goes to zero (also the reference).
    scroll_base: Vec2,
    /// `Time::elapsed_secs` at the anchor, for the accumulated-offset fold and
    /// the periodic re-anchor.
    scroll_anchor_elapsed: f32,
    /// `Time::elapsed_wrapped` at the anchor — the shader-clock (`globals.time`)
    /// value uploaded as `CloudParams::scroll_ref_time`.
    scroll_ref_time: f32,
    /// The next time (`Time::elapsed_secs`) the opt-in cloud-param debug log
    /// (`SL_VIEWER_LOG_CLOUDS`) may fire, throttling it to a readable cadence.
    next_log_at: f32,
}

/// Marks the star-field entity so [`drive_stars`] can centre / rotate it.
#[derive(Debug, Component)]
pub(crate) struct StarField;

/// The viewer's star-field state: the star material and the bloom texture
/// currently requested for it.
#[derive(Debug, Resource)]
pub(crate) struct StarState {
    /// The single star-field material, updated each frame by [`drive_stars`].
    material: Handle<StarMaterial>,
    /// The texture id currently requested for the bloom / star texture (the active
    /// sky frame's, or the built-in [`sl_client_bevy::DEFAULT_BLOOM_TEXTURE`]).
    star_key: Option<TextureKey>,
}

/// Everything one sky frame implies for the scene it lights: the shader uniforms,
/// where the two bodies are, which of them is up, and the light and ambient the
/// atmosphere yields.
///
/// Extracted because **three systems were deriving it, identically**:
/// `drive_sky`, `drive_clouds` and `drive_sun_moon_discs` each recomputed the
/// sun and moon directions, the up tests, the active light direction, the glow
/// ladder and the clamped light-norm from the same `SkySettings` — the comments in
/// two of them said "as in `drive_sky`", which is a copy admitting it is one. Three
/// copies of a derivation that must agree is three chances for them not to.
///
/// It is also what makes a sky **reachable without a session**: the derivation used
/// to be welded to `Res<EnvironmentState>` and a camera query, so the only way to
/// get a sky's uniforms was to be inside a running viewer. Now it is a function of
/// a `SkySettings`, which is a plain value — so `sl_viewer_render_fixtures`'s four
/// time-of-day scenes render the real atmosphere rather than four hand-copied
/// uniform blocks.
#[derive(Debug)]
pub struct ResolvedSky {
    /// The atmosphere shader's uniform block.
    pub params: SkyParams,
    /// The clamped light-norm the shaders dot against (`getClampedLightNorm`).
    pub lightnorm: Vec3,
    /// The sun's direction, in Bevy space.
    pub sun_dir: Vec3,
    /// The moon's direction, in Bevy space.
    pub moon_dir: Vec3,
    /// Whether the sun is above the horizon (`getIsSunUp`).
    pub sun_up: bool,
    /// Whether the moon is above the horizon (`getIsMoonUp`).
    pub moon_up: bool,
    /// `1.0` by day, `0.0` by night — the shaders' `sun_up_factor`.
    pub sun_up_factor: f32,
    /// The sun/moon glow factor (`getSunMoonGlowFactor`).
    pub glow_factor: f32,
    /// The active light's direction: the sun if it is up, else the moon if it is,
    /// else straight down (`getLightDirection`).
    pub light_dir: Vec3,
    /// The active body's atmospheric diffuse colour — the scene's directional
    /// light.
    pub diffuse: [f32; 3],
    /// The sky's total ambient colour.
    pub ambient: [f32; 3],
    /// The atmospheric sun colour a *surface* shader is lit by
    /// (`calcAtmosphericVarsLinear`'s `sunlit`) — see `atmospheric_sunlit`, and
    /// note that it is **not** [`diffuse`](Self::diffuse).
    pub sunlit: Vec3,
    /// The per-metre haze attenuation coefficient a surface shader reproduces
    /// `atten` from — see `haze_attenuation_coefficient`.
    pub haze_atten_coef: Vec3,
    /// What every lit legacy surface — prim faces, avatars, trees, terrain — is lit
    /// by, as the shared sky-lighting texture carries it. See `surface_sky_lighting`.
    pub surface_lighting: SkyLighting,
}

/// The sun's and the moon's directions in Bevy space, the reference's own
/// derivation (`LLSettingsSky::getSunDirection`): the body's orientation applied
/// to the Second Life X axis.
fn body_directions(sky: &SkySettings) -> (Vec3, Vec3) {
    let sun_dir = sl_to_bevy_object_rotation(&sky.sun_rotation)
        .mul_vec3(Vec3::X)
        .normalize();
    let moon_dir = sl_to_bevy_object_rotation(&sky.moon_rotation)
        .mul_vec3(Vec3::X)
        .normalize();
    (sun_dir, moon_dir)
}

/// The sun and moon colours the sky and cloud shaders are actually bound with —
/// which, for a **legacy (classic-mode)** sky, are not the frame's own.
///
/// `LLSettingsVOSky::applySpecial` pushes the frame's raw `sunlight_color`, and
/// for an EEP sky that is the end of it. But the WL sky and cloud shaders declare
/// `calculatesAtmospherics`, so every bind runs `LLRender::syncLightState`, and
/// **in classic mode that overwrites `sunlight_color` and `moonlight_color` with
/// the hardware light's colours** (`llrender.cpp`, guarded by
/// `LLRender::sClassicMode`). Those come from `LLPipeline::setupHWLights`, which
/// normalises each to a maximum component of `1.0` and then clamps it:
///
/// ```text
/// mSunDiffuse = psky->getSunlightColor();
/// if (max_color > 1.f) mSunDiffuse *= 1.f / max_color;
/// mSunDiffuse.clamp();
/// ```
///
/// and hands light 0 the *active* body's colour (`mHWLightColors[0] = sun_up ?
/// mSunDiffuse : mMoonDiffuse`), with both black when neither body is up.
///
/// This is not a detail. Linden's legacy `A-6PM` authors `sunlight_color`
/// `2.8386` and `A-6AM` `2.37` — well past 1 — so on those frames the sky the
/// reference draws is lit by `1.0`, not by what the frame says, while `A-12PM`
/// (`0.8999`) and `A-12AM` (`0.66`) are under the ceiling and pass through
/// untouched. Feeding the raw value to the shader made our sunset three times as
/// bright as the reference's with a glow twice as wide, and left noon and
/// midnight matching perfectly — which is exactly the shape of a clamp nobody had
/// ported (`viewer-sky-sunset-preset-glow-divergence`).
///
/// The **water** program declares `calculatesAtmospherics` too
/// (`llviewershadermgr.cpp`), so its `sunlight_color` is overwritten by the same
/// `syncLightState` — which is why [`atmospheric_sunlit`] reads the colours off
/// [`SkyParams`] rather than off the frame. That shader's *specular* colour is a
/// separate uniform from a separate source: `lldrawpoolwater.cpp` builds its own
/// `light_diffuse` from the frame's raw colour and binds that, and the water
/// module ports it there.
fn shader_light_colors(sky: &SkySettings) -> (Vec3, Vec3) {
    let raw = Vec3::from_array(color_alpha_rgb(sky.sunlight_color));
    // The reference shares one colour between the two bodies
    // (`getMoonlightColor` *is* `getSunlightColor`).
    if sky.reflection_probe_ambiance != 0.0 {
        // An EEP sky: not classic mode, so nothing overwrites the uniforms.
        return (raw, raw);
    }
    let (sun_dir, moon_dir) = body_directions(sky);
    let (sun_up, moon_up) = (sun_dir.y >= 0.0, moon_dir.y >= 0.0);
    if !sun_up && !moon_up {
        // "prevent underlighting from having neither lightsource facing us".
        return (Vec3::ZERO, Vec3::ZERO);
    }
    // Light 0 carries whichever body is up and the moon uniform carries the
    // moon's — and both are the same colour here, because the reference's two
    // bodies share one, so the "which body" branch cannot be observed. It is
    // stated rather than written out for exactly that reason: the day a sky
    // authors the moon a colour of its own, this is the line that has to grow a
    // second normalisation, not a line that silently kept working.
    let normalised = normalise_light_color(raw);
    (normalised, normalised)
}

/// One hardware light colour, the reference's way: scaled so its largest
/// component is at most `1.0`, then clamped per component. See
/// [`shader_light_colors`].
///
/// Per-component `f32` arithmetic (the glam vector operators trip the workspace
/// `arithmetic_side_effects` lint).
fn normalise_light_color(color: Vec3) -> Vec3 {
    let max_component = color.x.max(color.y).max(color.z);
    let scale = if max_component > 1.0 {
        1.0 / max_component
    } else {
        1.0
    };
    Vec3::new(
        (color.x * scale).clamp(0.0, 1.0),
        (color.y * scale).clamp(0.0, 1.0),
        (color.z * scale).clamp(0.0, 1.0),
    )
}

/// The reference `srgb_to_linear` (`class1/environment/srgbF.glsl`), per channel —
/// the CPU twin of the function every one of this viewer's atmosphere shaders
/// already carries, for the places where a shader's own decode has to be
/// reproduced before the value is handed to a *different* shader.
///
/// Per-component `f32` arithmetic (the glam vector operators trip the workspace
/// `arithmetic_side_effects` lint).
fn srgb_to_linear(color: Vec3) -> Vec3 {
    fn channel(value: f32) -> f32 {
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }
    Vec3::new(channel(color.x), channel(color.y), channel(color.z))
}

/// `RenderSkySunlightScale` — the multiplier `calcAtmosphericVarsLinear` finishes
/// `sunlit` with ("multiply to get similar colors as when the `scaleSoftClip`
/// implementation was doubling color values").
///
/// `1.0`, in both its HDR (`RenderHDRSkySunlightScale`) and non-HDR flavours, so
/// there is no branch to port — only a number. **Not** the `1.5` written beside
/// each of them in `LLSettingsVOSky::applySpecial`: that is the fallback an
/// `LLCachedControl` uses only when the setting does not exist, and `settings.xml`
/// declares both at `1.0` and non-persistent, so no saved value can move them. The
/// `1.5` was ported first, and lit every surface half as brightly again as the
/// reference (`viewer-sunlit-face-clips-two-channels`).
const SKY_SUNLIGHT_SCALE: f32 = 1.0;

/// The reference `calcAtmosphericVars` `amblit`, before the per-fragment half of
/// the calculation: the sky's ambient, lifted toward white by the cloud cover
/// (`tmpAmbient`), then `pow(tmpAmbient, 0.9) * 0.57`.
///
/// Per-component `f32` arithmetic, as [`normalise_light_color`] above.
fn atmospheric_amblit(params: &SkyParams) -> Vec3 {
    let amblit = |ambient: f32| -> f32 {
        let lifted = ambient + (1.0 - ambient) * params.cloud_shadow * 0.5;
        lifted.max(0.0).powf(0.9) * 0.57
    };
    Vec3::new(
        amblit(params.ambient_color.x),
        amblit(params.ambient_color.y),
        amblit(params.ambient_color.z),
    )
}

/// The lighting every lit **legacy** surface is given: the reference's deferred
/// `softenLight` inputs for a non-PBR surface, which `sky_lighting.wesl` lights
/// prim faces, avatars, trees and terrain with.
///
/// Those surfaces used to be lit by a Bevy directional light of fixed illuminance
/// tinted with [`ResolvedSky::diffuse`], and an ambient at a hand-tuned scale —
/// physically plausible, and about twice as bright as the reference on a sunlit
/// face, which is what `viewer-sunlit-face-clips-two-channels` measured. The
/// reference's model is not physical at all (a legacy sky combines in gamma
/// space), so it is ported rather than calibrated.
///
/// A sky is classic exactly when [`shader_light_colors`] treats it as one — a
/// frame with no `reflection_probe_ambiance` — so the sun a surface is lit by and
/// the sun the sky is drawn with cannot disagree about which model is in force.
fn surface_sky_lighting(sky: &SkySettings, params: &SkyParams, sunlit: Vec3) -> SkyLighting {
    SkyLighting {
        sunlit,
        amblit: atmospheric_amblit(params),
        probe_ambiance: sky.reflection_probe_ambiance,
        mode: if sky.reflection_probe_ambiance == 0.0 {
            SkyLightingMode::Classic
        } else {
            SkyLightingMode::Eep
        },
    }
}

/// The atmospheric sun colour a **surface** shader is lit by: the `sunlit` of
/// `calcAtmosphericVarsLinear` (`class1/windlight/atmosphericsFuncs.glsl`), which
/// is the active body's bound colour attenuated by the slab of atmosphere its
/// light crosses to reach the ground.
///
/// This is not [`ResolvedSky::diffuse`], though the two are close relatives.
/// `diffuse` is `LLSettingsSky::calculateLightSettings`, the CPU-side scene light,
/// and carries a second `transmittance` factor the shader's does not; `sunlit` is
/// what a fragment shader actually multiplies its lighting by, and is what a port
/// of one of those shaders has to be fed.
///
/// The attenuation term is "roughly cosecant(sun elevation)": a low sun's light
/// crosses far more atmosphere than one overhead, which is the whole reason a
/// sunset is orange — and, since this is what the water's specular highlight is
/// scaled by, the reason the reference's sun streak on the sea is orange too.
///
/// Per-component `f32` arithmetic, as [`normalise_light_color`] above.
fn atmospheric_sunlit(sky: &SkySettings, params: &SkyParams, lightnorm: Vec3) -> Vec3 {
    // The bound colours, not the frame's own: a classic-mode sky has had these
    // overwritten by the hardware light — see [`shader_light_colors`].
    let sunlight = if params.sun_up_factor >= 1.0 {
        params.sunlight_color
    } else {
        params.moonlight_color
    };
    let slab = params.density_multiplier * params.max_y;
    let quarter_haze = params.haze_density * 0.25;
    // The reference floors the divisor rather than the elevation, so a body exactly
    // on the horizon attenuates by a very large but finite factor.
    let above_horizon = 1.0 / lightnorm.y.max(1e-6);
    let attenuated = |density: f32, channel: f32| -> f32 {
        channel * (-(density + quarter_haze) * slab * above_horizon).exp()
    };
    let lit = Vec3::new(
        attenuated(params.blue_density.x, sunlight.x),
        attenuated(params.blue_density.y, sunlight.y),
        attenuated(params.blue_density.z, sunlight.z),
    );
    // `if (classic_mode < 1) sunlit = srgb_to_linear(sunlit)`: a legacy sky's is
    // left in sRGB and used as though it were linear, which is a deliberate part of
    // how classic mode looks, not an oversight to correct.
    let lit = if sky.reflection_probe_ambiance == 0.0 {
        lit
    } else {
        srgb_to_linear(lit)
    };
    Vec3::new(
        lit.x * SKY_SUNLIGHT_SCALE,
        lit.y * SKY_SUNLIGHT_SCALE,
        lit.z * SKY_SUNLIGHT_SCALE,
    )
}

/// The per-metre haze attenuation coefficient: `atten = exp(-coef * distance)`,
/// the `atten` output of `calcAtmosphericVars` with the line-integral's distance
/// factored back out, so a shader that knows how far away its fragment is can
/// reproduce it from one `vec3`.
///
/// The reference computes it as
/// `exp(-combined_haze * (rel_pos_len * density_multiplier) * distance_multiplier)`
/// with `combined_haze = max(blue_density + haze_density, 1e-6)` — everything but
/// `rel_pos_len` is per-frame, which is what makes this a uniform.
///
/// Per-component `f32` arithmetic, as [`normalise_light_color`] above.
fn haze_attenuation_coefficient(params: &SkyParams) -> Vec3 {
    let scale = params.density_multiplier * params.distance_multiplier;
    let coefficient = |density: f32| -> f32 { (density + params.haze_density).max(1e-6) * scale };
    Vec3::new(
        coefficient(params.blue_density.x),
        coefficient(params.blue_density.y),
        coefficient(params.blue_density.z),
    )
}

/// Resolve one sky frame into everything the scene needs from it. See
/// [`ResolvedSky`].
#[must_use]
pub fn resolve_sky(sky: &SkySettings) -> ResolvedSky {
    // Sun / moon directions in Bevy space, and which body is up (the reference
    // tests the Second Life up component, which maps to Bevy `y`).
    let (sun_dir, moon_dir) = body_directions(sky);
    let sun_up = sun_dir.y >= 0.0;
    let moon_up = moon_dir.y >= 0.0;

    // The active light direction (`getLightDirection`): sun if up, else moon if
    // up, else straight down.
    let light_dir = if sun_up {
        sun_dir
    } else if moon_up {
        moon_dir
    } else {
        Vec3::NEG_Y
    };

    let sun_up_factor = if sun_up { 1.0 } else { 0.0 };
    // `getSunMoonGlowFactor`: full by day, a small moon-brightness fraction by
    // night, none when neither body is up.
    let glow_factor = if sun_up {
        1.0
    } else if moon_up {
        sky.moon_brightness * 0.25
    } else {
        0.0
    };

    // The clamped light-norm the shader dots against (`getClampedLightNorm`
    // floors the up component at -0.1).
    let lightnorm = Vec3::new(light_dir.x, light_dir.y.max(-0.1), light_dir.z);

    // Scene lighting from the sky (`calculateLightSettings`).
    let lighting = calculate_light_settings(sky, light_dir.y, moon_up);
    let diffuse = if sun_up {
        lighting.sun_diffuse
    } else if moon_up {
        lighting.moon_diffuse
    } else {
        [1.0, 1.0, 1.0]
    };

    let params = sky_params(sky, lightnorm, sun_up_factor, glow_factor);
    let sunlit = atmospheric_sunlit(sky, &params, lightnorm);
    let haze_atten_coef = haze_attenuation_coefficient(&params);
    let surface_lighting = surface_sky_lighting(sky, &params, sunlit);

    ResolvedSky {
        params,
        lightnorm,
        sun_dir,
        moon_dir,
        sun_up,
        moon_up,
        sun_up_factor,
        glow_factor,
        light_dir,
        diffuse,
        ambient: lighting.total_ambient,
        sunlit,
        haze_atten_coef,
        surface_lighting,
    }
}

/// The atmospheric inputs the sky / cloud shaders are bound with for one sky
/// frame — the `skyV.glsl` / `cloudsV.glsl` uniform block, as this crate's own
/// sky resolution builds it.
///
/// Reported by the scene dump, and that is what it is for: two viewers can agree
/// about a sky's name, its sun direction and everything else a dump carries and
/// still draw very different skies, because what a shader runs on is this block.
/// A dump without it can only say *that* they differ, never whether the
/// divergence is in the numbers or in the maths.
#[derive(Debug, Clone, Copy)]
pub struct SkyShaderInputs {
    /// The sun's colour (`sunlight_color`).
    pub sunlight_color: [f32; 3],
    /// The moon's colour — the reference shares the sun's.
    pub moonlight_color: [f32; 3],
    /// The sky's ambient (the reference's `getTotalAmbient`).
    pub ambient_color: [f32; 3],
    /// `blue_horizon`.
    pub blue_horizon: [f32; 3],
    /// `blue_density`.
    pub blue_density: [f32; 3],
    /// `haze_horizon`.
    pub haze_horizon: f32,
    /// `haze_density`.
    pub haze_density: f32,
    /// `density_multiplier`.
    pub density_multiplier: f32,
    /// `distance_multiplier`.
    pub distance_multiplier: f32,
    /// `max_y`, the altitude the sky ray is clamped to.
    pub max_y: f32,
    /// `gamma`.
    pub gamma: f32,
    /// The glow triple: size, an unused component, focus.
    pub glow: [f32; 3],
    /// `cloud_color`.
    pub cloud_color: [f32; 3],
    /// `cloud_shadow`.
    pub cloud_shadow: f32,
    /// `cloud_scale`.
    pub cloud_scale: f32,
    /// `cloud_variance`.
    pub cloud_variance: f32,
    /// `1.0` when the sun is up, `0.0` when it is not.
    pub sun_up_factor: f32,
    /// The anti-solar glow factor (`getSunMoonGlowFactor`).
    pub sun_moon_glow_factor: f32,
    /// `star_brightness`, already scaled the way the reference scales it.
    pub star_brightness: f32,
    /// `moisture_level` (the rainbow overlay).
    pub moisture_level: f32,
    /// `droplet_radius` (the rainbow overlay).
    pub droplet_radius: f32,
    /// `ice_level` (the halo overlay).
    pub ice_level: f32,
    /// The "fake HDR" scale the linearised sky colour is multiplied by.
    pub sky_hdr_scale: f32,
    /// `reflection_probe_ambiance` — zero for a legacy sky.
    pub reflection_probe_ambiance: f32,
    /// Whether this is a legacy / classic-mode sky (the reference's
    /// `canAutoAdjust` with the auto-adjust setting off).
    pub classic_mode: bool,
}

/// The shader inputs one sky frame resolves to under the app's `overrides` —
/// see [`SkyShaderInputs`].
#[must_use]
pub fn sky_shader_inputs(sky: &SkySettings, overrides: &SkyOverrides) -> SkyShaderInputs {
    let resolved = resolve_sky(sky);
    let params = &overridden_sky_params(resolved.params, sky, overrides);
    SkyShaderInputs {
        sunlight_color: params.sunlight_color.to_array(),
        moonlight_color: params.moonlight_color.to_array(),
        ambient_color: params.ambient_color.to_array(),
        blue_horizon: params.blue_horizon.to_array(),
        blue_density: params.blue_density.to_array(),
        haze_horizon: params.haze_horizon,
        haze_density: params.haze_density,
        density_multiplier: params.density_multiplier,
        distance_multiplier: params.distance_multiplier,
        max_y: params.max_y,
        gamma: sky.gamma,
        glow: params.glow.to_array(),
        cloud_color: color_rgb(sky.cloud_color),
        cloud_shadow: params.cloud_shadow,
        cloud_scale: sky.cloud_scale,
        cloud_variance: sky.cloud_variance,
        sun_up_factor: params.sun_up_factor,
        sun_moon_glow_factor: params.sun_moon_glow_factor,
        star_brightness: sky.star_brightness,
        moisture_level: params.moisture_level,
        droplet_radius: params.droplet_radius,
        ice_level: params.ice_level,
        sky_hdr_scale: params.sky_hdr_scale,
        reflection_probe_ambiance: sky.reflection_probe_ambiance,
        classic_mode: sky.reflection_probe_ambiance == 0.0,
    }
}

/// Startup: spawn the sky dome (with its material) and the scene's directional
/// light, and register [`SkyState`].
pub(crate) fn setup_sky(
    mut commands: Commands,
    environment: Res<EnvironmentState>,
    overrides: Res<RenderOverrides>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let placeholder = images.add(placeholder_image());
    // Seed the material from the current environment at ground level and the
    // current day position; `drive_sky` refines it every frame.
    let sky = environment.sky_at(0.0, day_position(&environment));
    let params = sky.map_or_else(default_sky_params, |sky| {
        sky_params(&sky, Vec3::Y, 1.0, 1.0)
    });
    let material = materials.add(SkyMaterial {
        params,
        rainbow: placeholder.clone(),
        halo: placeholder.clone(),
    });
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(SKY_DOME_RADIUS))),
        MeshMaterial3d(material.clone()),
        Transform::default(),
        // The sky never casts shadows (P24 adds cascaded shadow maps for the sun).
        NotShadowCaster,
        SkyDome,
        environment_render_layers(),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: SCENE_LIGHT_ILLUMINANCE,
            // P24.1: cast cascaded shadow maps from the sun / moon. Disabled by the
            // `SL_VIEWER_SUN_SHADOWS=0` experiment override to measure the total
            // per-frame cost of the directional-shadow subsystem (the ungated
            // caster cull plus the shadow-map render).
            shadow_maps_enabled: !overrides.shadows.sun_disabled,
            ..default()
        },
        // Cascades tuned to region scale so shadows cover an avatar plus nearby
        // prims and terrain (`drive_sky` keeps the direction on the active body).
        shadow_cascades_for(overrides.shadows.cascades.unwrap_or(4)),
        Transform::default().looking_to(Vec3::new(-0.4, -1.0, -0.3), Vec3::Y),
        // The main layer, like any light without layers of its own, plus the
        // shadow-only layer no camera draws — so the own avatar's head keeps its
        // shadow in mouselook while the view from inside it does not show it.
        scene_sun_render_layers(),
        SceneSun,
    ));
    // The shadow-free mirror sun: lights reflection-probe captures without
    // building shadow cascades for their cameras (see [`SceneSunMirror`]). It
    // carries no `CascadeShadowConfig` and `shadow_maps_enabled = false`, and
    // renders only on the probe layers, so it never touches the main view.
    commands.spawn((
        DirectionalLight {
            illuminance: SCENE_LIGHT_ILLUMINANCE,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default().looking_to(Vec3::new(-0.4, -1.0, -0.3), Vec3::Y),
        mirror_sun_render_layers(),
        SceneSunMirror,
    ));
    commands.insert_resource(SkyState {
        material,
        rainbow_key: None,
        halo_key: None,
    });
}

/// Keep the sky and cloud domes centred on the camera each frame, so the
/// atmosphere always surrounds the viewpoint (the reference renders the domes
/// camera-relative).
#[expect(
    clippy::type_complexity,
    reason = "a Bevy query filter selecting both dome markers so they follow the camera together"
)]
pub(crate) fn center_sky_on_camera(
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    mut domes: Query<&mut Transform, Or<(With<SkyDome>, With<CloudDome>)>>,
) {
    let Ok(camera) = camera.single() else {
        return;
    };
    let translation = camera.translation();
    for mut transform in &mut domes {
        // Only write when the camera actually moved: an unconditional write
        // marks the dome `Transform` changed every frame and re-propagates /
        // re-extracts both domes even with a parked camera.
        if transform.translation != translation {
            transform.translation = translation;
        }
    }
}

/// Whether the `SL_VIEWER_LOG_SKY_HDR` diagnostic is on: the sky's "fake HDR"
/// scale, the sun's altitude, and the decoded sun-disc texture are logged as they
/// change. Resolved once per process — the gate is tested from three per-frame
/// sites, and the environment is fixed at launch.
fn log_sky_hdr() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("SL_VIEWER_LOG_SKY_HDR").is_some())
}

/// Whether the `SL_VIEWER_LOG_CLOUDS` diagnostic is on: the EEP cloud settings and
/// the resolved cloud-noise texture are logged (throttled) for an A/B against
/// Firestorm. Resolved once per process — the gate is tested from three per-frame
/// sites, and the environment is fixed at launch.
fn log_clouds() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("SL_VIEWER_LOG_CLOUDS").is_some())
}

/// What the sky is painted from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the environment that
/// schedules the frames, and the app's render overrides of how they are drawn.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SkyInputs<'w> {
    /// The environment the sky frames come from.
    environment: Res<'w, EnvironmentState>,
    /// The app's render overrides (the sky's colour pipeline, the probes'
    /// share of the ambient).
    overrides: Res<'w, RenderOverrides>,
}

/// The stores the sky is painted through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the sky material, the
/// texture manager its cloud maps come from, and the image store those decode
/// into.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SkyStores<'w> {
    /// The sky material the shader uniforms are written into.
    materials: ResMut<'w, Assets<SkyMaterial>>,
    /// The texture manager the cloud maps are fetched through.
    textures: ResMut<'w, TextureManager>,
    /// The image store those maps decode into.
    images: ResMut<'w, Assets<Image>>,
}

/// The sun / moon discs' stores, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DiscStores<'w> {
    /// The disc material.
    materials: ResMut<'w, Assets<SunDiscMaterial>>,
    /// The texture manager the disc textures are fetched through.
    textures: ResMut<'w, TextureManager>,
}

/// What the disc diagnostic last said, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam), so it logs on a change
/// rather than every frame.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(crate) struct DiscLog<'s> {
    /// The HDR scale last logged.
    last_logged_hdr: Local<'s, Option<f32>>,
    /// The sun's height last logged.
    last_logged_sun_y: Local<'s, Option<f32>>,
}

/// Fold the current environment + camera altitude into the sky material, the
/// directional light, and the ambient light, and (re)request the sky's rainbow /
/// halo overlay textures boosted.
///
/// Every write is guarded on an actual value change (the texture_anim
/// compare-then-`get_mut` idiom): an unguarded sun-`Transform` write dirties
/// [`SceneSun`] via `Mut` change detection even when R20's texel-snap left the
/// direction unchanged, which recomputes the four shadow cascades and re-culls
/// every outdoor caster each frame; the material / ambient / exposure writes
/// likewise re-prepared or re-flagged their targets per frame. Under a static
/// environment and camera this system now writes nothing; under a live day cycle
/// it writes once per day-cycle sampling step ([`DAY_POSITION_STEPS`]) rather
/// than once per frame, because every one of those guards is float equality on a
/// value derived from the sampled day position.
///
/// That holds for the ambient because the write is the *whole* value the frame
/// asks for, reflection-probe suppression included ([`sky_ambient_light`]). A
/// second system scaling [`GlobalAmbientLight`] afterwards would break the guard
/// here — the sky would compare its own value against a scaled one and rewrite
/// every frame — as well as decaying the resource whenever this system
/// early-returns.
#[expect(
    clippy::type_complexity,
    reason = "one query over both directional lights (shadow sun + shadow-free mirror)"
)]
pub(crate) fn drive_sky(
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    inputs: SkyInputs,
    mut state: ResMut<SkyState>,
    stores: SkyStores,
    // Both the shadow-casting [`SceneSun`] and the shadow-free
    // [`SceneSunMirror`]; both take the texel-snapped direction, so both settle
    // between snap steps (the mirror only lights reflection-probe captures,
    // where a sub-texel angular step is invisible).
    mut suns: Query<
        (&mut Transform, &mut DirectionalLight),
        Or<(With<SceneSun>, With<SceneSunMirror>)>,
    >,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut exposure_range: ResMut<crate::exposure::ExposureRange>,
) {
    let SkyStores {
        mut materials,
        mut textures,
        mut images,
    } = stores;
    let SkyInputs {
        environment,
        overrides,
    } = inputs;
    let altitude = camera.single().map_or(0.0, |camera| camera.translation().y);
    let position = day_position(&environment);
    let Some(sky) = environment.sky_at(altitude, position) else {
        return;
    };

    // Publish the active sky's dynamic-exposure inputs (the `sky_hdr_scale`
    // counterweight) so the exposure pass tracks the exact frame drawn here rather
    // than re-deriving the altitude-blended sky; `refresh_exposure` resolves them
    // into a range with the live settings. `can_auto_adjust` is the reference's
    // `mCanAutoAdjust` — true for a legacy sky, which our decode collapses to
    // `reflection_probe_ambiance == 0` (an EEP sky that explicitly authors an ambiance
    // of exactly 0 is declaring "no HDR", so treating it as legacy is behaviourally
    // identical: both stay inert).
    let new_range = crate::exposure::ExposureRange {
        reflection_probe_ambiance: sky.reflection_probe_ambiance,
        gamma: sky.gamma,
        can_auto_adjust: sky.reflection_probe_ambiance == 0.0,
    };
    if *exposure_range != new_range {
        *exposure_range = new_range;
    }

    // Every derivation this system used to do inline. See `ResolvedSky`.
    let resolved = resolve_sky(&sky);
    let light_dir = resolved.light_dir;
    let diffuse = resolved.diffuse;

    // The texture_anim idiom: read-only compare, `get_mut` (and so a material
    // re-prepare) only when the resolved params actually changed.
    let params = overridden_sky_params(resolved.params, &sky, &overrides.sky);
    if materials
        .get(&state.material)
        .is_some_and(|material| material.params != params)
        && let Some(mut material) = materials.get_mut(&state.material)
    {
        material.params = params;
    }

    // The light travels *toward* its forward axis, i.e. away from the body, so
    // its forward is the negated light direction. Both suns snap the direction
    // to a texel-equivalent angular grid first (R20): the real-time day cycle
    // rotates the sun a hair every frame, which rotates the cascaded shadow
    // map's light-space texel grid and makes the ground shadows shimmer — Bevy
    // texel-snaps the cascade origin, but a per-frame-rotating light defeats
    // it. Snapping holds the direction bit-stable between steps, which also
    // lets the `set_if_neq` below skip the write (and the shadow-cascade
    // rebuild it would trigger) entirely between steps. The shadow-free mirror
    // (probe-capture lighting only) takes the same snapped direction so it
    // settles too — a sub-texel step is invisible in a probe. The visible sun
    // disc, sky, and light colour still use the un-snapped direction. Pick a
    // safe up when the body is near the zenith (forward near-parallel to +Y).
    let dir = snap_shadow_direction(light_dir);
    let forward = Vec3::new(-dir.x, -dir.y, -dir.z);
    let up = if forward.dot(Vec3::Y).abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let sun_transform = Transform::default().looking_to(forward, up);
    let sun_color = Color::linear_rgb(
        diffuse[0].clamp(0.0, 1.0),
        diffuse[1].clamp(0.0, 1.0),
        diffuse[2].clamp(0.0, 1.0),
    );
    for (mut transform, mut light) in &mut suns {
        transform.set_if_neq(sun_transform);
        if light.color != sun_color {
            light.color = sun_color;
        }
    }

    // The lighting every legacy surface shades itself with, written in place and
    // only when it changed (`write_sky_lighting` compares the texels), so the
    // day-cycle quantisation holds here as it does for every other write.
    write_sky_lighting(&mut images, &resolved.surface_lighting);

    // Ambient from the sky's total ambient, already carrying the reflection probe's
    // share of it — see `sky_ambient_light`.
    let (ambient_color, ambient_brightness) = sky_ambient_light(
        resolved.ambient,
        crate::probes::probe_ambient_scale(&overrides),
    );
    if ambient.color != ambient_color
        || ambient.brightness.to_bits() != ambient_brightness.to_bits()
    {
        ambient.color = ambient_color;
        ambient.brightness = ambient_brightness;
    }

    // Fetch the sky's referenced rainbow / halo textures boosted (the sky frame's
    // own, or the reference built-ins) so they resolve ahead of ordinary faces.
    // Only on a key change: the boost request is persistent in the store, and an
    // unconditional re-request every frame marks both `TextureManager` and
    // `SkyState` changed with identical values.
    let rainbow_key = Some(
        sky.rainbow_texture
            .unwrap_or_else(|| TextureKey::from(sl_client_bevy::DEFAULT_RAINBOW_TEXTURE)),
    );
    let halo_key = Some(
        sky.halo_texture
            .unwrap_or_else(|| TextureKey::from(sl_client_bevy::DEFAULT_HALO_TEXTURE)),
    );
    if state.rainbow_key != rainbow_key {
        if let Some(key) = rainbow_key {
            textures.request_boosted(key, SKY_BOOST_PRIORITY);
        }
        state.rainbow_key = rainbow_key;
    }
    if state.halo_key != halo_key {
        if let Some(key) = halo_key {
            textures.request_boosted(key, SKY_BOOST_PRIORITY);
        }
        state.halo_key = halo_key;
    }
}

/// Swap a decoded sky texture into the material when its rainbow / halo id
/// resolves.
pub(crate) fn apply_sky_textures(
    mut decoded: MessageReader<TextureDecoded>,
    state: Res<SkyState>,
    store: Res<DecodedTextures>,
    mut materials: ResMut<Assets<SkyMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for &TextureDecoded(id) in decoded.read() {
        let is_rainbow = state.rainbow_key == Some(id);
        let is_halo = state.halo_key == Some(id);
        if !is_rainbow && !is_halo {
            continue;
        }
        let Some(decoded) = store.get(id) else {
            // The fetch/decode failed; the overlay keeps its placeholder (and the
            // default moisture / ice of 0 makes it a no-op anyway).
            continue;
        };
        let handle = images.add(upload_decoded(decoded, TextureUpload::WORLD_COLOR));
        let Some(mut material) = materials.get_mut(&state.material) else {
            return;
        };
        if is_rainbow {
            material.rainbow = handle.clone();
        }
        if is_halo {
            material.halo = handle;
        }
    }
}

/// Startup: spawn the sun / moon disc billboards (a shared unit quad + a
/// [`SunDiscMaterial`] each, initially hidden) and register [`DiscState`].
pub(crate) fn setup_sun_moon_discs(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SunDiscMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let placeholder = images.add(placeholder_image());
    // A shared 1×1 quad (centred, +Z normal); the billboards scale it to the disc
    // size and orient it toward the camera each frame.
    let quad = meshes.add(Rectangle::new(1.0, 1.0));

    let sun_material = materials.add(SunDiscMaterial {
        params: SunDiscParams {
            brightness: 1.0,
            blend_factor: 0.0,
            moon_mode: 0.0,
            up_component: 0.0,
            // Seeded at the legacy no-op; `drive_sun_moon_discs` sets the active
            // sky frame's scale each frame.
            sky_hdr_scale: 1.0,
        },
        diffuse: placeholder.clone(),
        alt_diffuse: placeholder.clone(),
    });
    let moon_material = materials.add(SunDiscMaterial {
        params: SunDiscParams {
            brightness: 1.0,
            blend_factor: 0.0,
            moon_mode: 1.0,
            up_component: 0.0,
            sky_hdr_scale: 1.0,
        },
        diffuse: placeholder.clone(),
        alt_diffuse: placeholder.clone(),
    });

    commands.spawn((
        Mesh3d(quad.clone()),
        MeshMaterial3d(sun_material.clone()),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
        SunDisc,
        // A sky backdrop, so the discs sort behind world-anchored transparent
        // overlays (name tags and the like) instead of by their 2000 m distance.
        SkyBackdrop::HeavenlyBody,
        environment_render_layers(),
    ));
    commands.spawn((
        Mesh3d(quad),
        MeshMaterial3d(moon_material.clone()),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
        MoonDisc,
        SkyBackdrop::HeavenlyBody,
        environment_render_layers(),
    ));

    commands.insert_resource(DiscState {
        sun_material,
        moon_material,
        sun_key: None,
        moon_key: None,
    });
}

/// Aim, scale, colour, and show / hide the sun and moon discs for the active sky
/// frame, and (re)request their sun / moon textures boosted.
#[expect(
    clippy::type_complexity,
    reason = "two Bevy queries whose disjointness filters keep the sun / moon discs distinct"
)]
pub(crate) fn drive_sun_moon_discs(
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    inputs: SkyInputs,
    mut state: ResMut<DiscState>,
    stores: DiscStores,
    mut sun: Query<(&mut Transform, &mut Visibility), (With<SunDisc>, Without<MoonDisc>)>,
    mut moon: Query<(&mut Transform, &mut Visibility), (With<MoonDisc>, Without<SunDisc>)>,
    log: DiscLog,
) {
    let DiscStores {
        mut materials,
        mut textures,
    } = stores;
    let DiscLog {
        mut last_logged_hdr,
        mut last_logged_sun_y,
    } = log;
    let SkyInputs {
        environment,
        overrides,
    } = inputs;
    let Ok(camera) = camera.single() else {
        return;
    };
    let camera_pos = camera.translation();
    let position = day_position(&environment);
    let Some(sky) = environment.sky_at(camera_pos.y, position) else {
        return;
    };

    // The frame's bodies, shared with `drive_sky` rather than recomputed here — it
    // used to be a verbatim copy. See `ResolvedSky`.
    let ResolvedSky {
        sun_dir,
        moon_dir,
        sun_up,
        moon_up,
        ..
    } = resolve_sky(&sky);

    // Aim each disc when its body is up, and show only the bodies above the
    // horizon (`getIsSunUp` / `getIsMoonUp`) whose frame names a texture — see
    // `disc_drawn`. `set_if_neq` throughout: with a parked camera and a fixed sky
    // nothing here changes, and an unconditional write would re-extract both
    // discs every frame.
    let sun_drawn = disc_drawn(sun_up, sky.sun_texture);
    let moon_drawn = disc_drawn(moon_up, sky.moon_texture);
    if let Ok((mut transform, mut vis)) = sun.single_mut() {
        if sun_drawn {
            transform.set_if_neq(disc_transform(
                camera_pos,
                sun_dir,
                sky.sun_scale,
                SUN_DISK_RADIUS,
            ));
        }
        vis.set_if_neq(visible_if(sun_drawn));
    }
    if let Ok((mut transform, mut vis)) = moon.single_mut() {
        if moon_drawn {
            transform.set_if_neq(disc_transform(
                camera_pos,
                moon_dir,
                sky.moon_scale,
                MOON_DISK_RADIUS,
            ));
        }
        vis.set_if_neq(visible_if(moon_drawn));
    }

    // The sun disc is untinted (the reference `sunDiscF` ignores its bound diffuse
    // colour); the moon disc is scaled by the sky's moon brightness and faded near
    // the horizon by its up component (`moonF`). Both are scaled by the sky's
    // "fake HDR" factor so they sit in the same range as the sky dome behind them
    // (1.0 for a legacy sky; > 1.0 for an EEP probe-ambiance sky, so the disc
    // blows out instead of rendering a flat grey).
    let (_linearize, hdr_scale) = colour_pipeline(&sky, &overrides.sky);
    // On-change diagnostic (env-gated, matching `SL_VIEWER_LOG_CLOUDS`): confirm
    // whether the active sky is on the EEP "fake HDR" path — a non-zero
    // `reflection_probe_ambiance` gives `sky_hdr_scale > 1.0`. A legacy sky logs
    // `1.0` (a no-op).
    if log_sky_hdr() && *last_logged_hdr != Some(hdr_scale) {
        *last_logged_hdr = Some(hdr_scale);
        info!(
            "sky hdr: reflection_probe_ambiance={:.4} gamma={:.4} sky_hdr_scale={:.4}",
            sky.reflection_probe_ambiance, sky.gamma, hdr_scale
        );
    }
    // Log the sun's altitude (Bevy y = up component) when it moves — for
    // comparing where a World ▸ Environment selection puts the sun (a Day Cycle
    // frame sampled from the region's own cycle vs an authored Legacy / Modern
    // preset). `sun_up` says whether the disc is drawn at all.
    if log_sky_hdr() && last_logged_sun_y.is_none_or(|prev| (prev - sun_dir.y).abs() > 0.02) {
        *last_logged_sun_y = Some(sun_dir.y);
        info!(
            "sun position: selection={:?} up_component={:.3} (sun_up={sun_up}) sun_dir=({:.3},{:.3},{:.3})",
            environment.fixed(),
            sun_dir.y,
            sun_dir.x,
            sun_dir.y,
            sun_dir.z
        );
    }
    // Compare-then-`get_mut` (the texture_anim idiom): a disc material is only
    // re-prepared when its params actually changed.
    let sun_params = materials.get(&state.sun_material).map(|material| {
        let mut params = material.params;
        params.up_component = sun_dir.y;
        params.sky_hdr_scale = hdr_scale;
        (params, params != material.params)
    });
    if let Some((params, true)) = sun_params
        && let Some(mut material) = materials.get_mut(&state.sun_material)
    {
        material.params = params;
    }
    let moon_params = materials.get(&state.moon_material).map(|material| {
        let mut params = material.params;
        params.brightness = sky.moon_brightness;
        params.up_component = moon_dir.y;
        params.sky_hdr_scale = hdr_scale;
        (params, params != material.params)
    });
    if let Some((params, true)) = moon_params
        && let Some(mut material) = materials.get_mut(&state.moon_material)
    {
        material.params = params;
    }

    // Fetch the frame's disc textures boosted so they resolve ahead of ordinary
    // faces — and nothing for a body whose frame names none, which has no disc
    // to put it on. Only on a key change: the boost request is persistent in the
    // store, and re-requesting per frame marks `TextureManager` and `DiscState`
    // changed with identical values.
    if state.sun_key != sky.sun_texture {
        if let Some(key) = sky.sun_texture {
            textures.request_boosted(key, SKY_BOOST_PRIORITY);
        }
        state.sun_key = sky.sun_texture;
    }
    if state.moon_key != sky.moon_texture {
        if let Some(key) = sky.moon_texture {
            textures.request_boosted(key, SKY_BOOST_PRIORITY);
        }
        state.moon_key = sky.moon_texture;
    }
}

/// Whether a sun or moon disc is drawn: its body is above the horizon **and**
/// the sky frame names a texture for it.
///
/// The second half is the reference's, and it is not a fallback to a built-in
/// disc: `LLDrawPoolWLSky::renderHeavenlyBodies` renders the sun disc "if and
/// only if we have a texture defined", and a nil id binds none
/// (`LLVOSky::setSunTextures`). The default sky itself names no sun texture
/// (`GetDefaultSunTextureId` is null), and neither does OpenSim's — so on either
/// the sun is its glow alone.
const fn disc_drawn(up: bool, texture: Option<TextureKey>) -> bool {
    up && texture.is_some()
}

/// Swap a decoded disc texture into the sun / moon material when its id resolves.
pub(crate) fn apply_disc_textures(
    mut decoded: MessageReader<TextureDecoded>,
    state: Res<DiscState>,
    store: Res<DecodedTextures>,
    mut materials: ResMut<Assets<SunDiscMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for &TextureDecoded(id) in decoded.read() {
        let is_sun = state.sun_key == Some(id);
        let is_moon = state.moon_key == Some(id);
        if !is_sun && !is_moon {
            continue;
        }
        let Some(decoded) = store.get(id) else {
            // The fetch/decode failed; the disc keeps its (transparent) placeholder.
            continue;
        };
        // Diagnostic (env-gated) for the grey sun-disc investigation
        // (viewer-sun-disc-grey-aditi-hdr-scale): dump the decoded disc's
        // dimensions, source component count (3 = no alpha ⇒ opaque, 4 = RGBA),
        // and a few RGBA samples (centre / mid-radius / corner). The reference sun
        // texture is a soft, low-alpha glow that lets the bright near-sun haze show
        // through; if ours decodes as a hard opaque disc it reads as a grey hole.
        if log_sky_hdr() {
            let (w, h) = (decoded.width, decoded.height);
            // Integer texel fetch (no `as` casts, per the workspace lints): clamp
            // the requested texel into range and index the RGBA8 buffer.
            let texel = |x: u32, y: u32| -> [u8; 4] {
                let x = x.min(w.saturating_sub(1));
                let y = y.min(h.saturating_sub(1));
                let (Ok(x), Ok(y), Ok(w)) =
                    (usize::try_from(x), usize::try_from(y), usize::try_from(w))
                else {
                    return [0, 0, 0, 0];
                };
                let off = y.saturating_mul(w).saturating_add(x).saturating_mul(4);
                decoded
                    .pixels
                    .get(off..off.saturating_add(4))
                    .and_then(|s| <[u8; 4]>::try_from(s).ok())
                    .unwrap_or([0, 0, 0, 0])
            };
            // `checked_div` (not bare `/`) to satisfy the workspace
            // `arithmetic_side_effects` lint: centre, ~0.85-radius, and a corner.
            let half_w = w.checked_div(2).unwrap_or(0);
            let half_h = h.checked_div(2).unwrap_or(0);
            let mid_h = h.saturating_mul(17).checked_div(20).unwrap_or(0);
            let edge_w = w.checked_div(50).unwrap_or(0);
            let edge_h = h.checked_div(50).unwrap_or(0);
            info!(
                "disc texture {}: {w}x{h} components={} centre={:?} mid={:?} corner={:?}",
                if is_sun { "SUN" } else { "MOON" },
                decoded.components,
                texel(half_w, half_h),
                texel(half_w, mid_h),
                texel(edge_w, edge_h),
            );
        }
        let handle = images.add(upload_decoded(decoded, TextureUpload::WORLD_COLOR));
        let target = if is_sun {
            &state.sun_material
        } else {
            &state.moon_material
        };
        if let Some(mut material) = materials.get_mut(target) {
            // Both texture slots share the id until the day cycle (P22.6) drives a
            // separate next-frame texture and the blend factor between them.
            material.diffuse = handle.clone();
            material.alt_diffuse = handle;
        }
    }
}

/// Startup: spawn the cloud dome (with its material, initially hidden until an
/// environment selects a sky frame) and register [`CloudState`].
pub(crate) fn setup_clouds(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<CloudMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let placeholder = images.add(placeholder_image());
    let material = materials.add(CloudMaterial {
        params: default_cloud_params(),
        cloud_noise: placeholder.clone(),
        cloud_noise_next: placeholder.clone(),
        // `drive_clouds` mirrors the sky dome's inputs in from its first frame.
        sky: default_sky_params(),
        rainbow: placeholder.clone(),
        halo: placeholder,
    });
    commands.spawn((
        Mesh3d(meshes.add(build_cloud_dome_mesh())),
        MeshMaterial3d(material.clone()),
        Transform::default(),
        // The cloud layer never casts shadows (like the sky dome).
        NotShadowCaster,
        CloudDome,
        // A sky backdrop: the dome is centred on the camera, so Bevy's distance sort
        // would make it the *nearest* transparent object and draw it over every
        // world-anchored overlay in front of it (`viewer-nametags-occluded-by-clouds`).
        SkyBackdrop::Clouds,
        environment_render_layers(),
    ));
    commands.insert_resource(CloudState {
        material,
        cloud_key: None,
        scroll_rate: Vec2::ZERO,
        scroll_base: Vec2::ZERO,
        scroll_anchor_elapsed: 0.0,
        scroll_ref_time: 0.0,
        next_log_at: 0.0,
    });
}

/// The anchor the GPU integrates the cloud scroll from: the offset `base` at
/// `at` (`Time::elapsed_secs`), moving at `rate` offset units per second.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScrollAnchor {
    /// The scroll rate uploaded, in offset units per second.
    rate: Vec2,
    /// The accumulated offset at the anchor.
    base: Vec2,
    /// When the anchor was taken.
    at: f32,
}

/// The new cloud-scroll anchor at `elapsed`, or `None` while `current` still
/// holds — the reference's `LLEnvironment::updateCloudScroll`, integrated
/// GPU-side between anchors.
///
/// The layer moves at the sky's `sky_rate` unless the clouds are `paused`,
/// when it moves at zero. A change of the rate the layer moves at re-anchors,
/// folding what has accumulated so far into the base so the clouds do not
/// jump; so does an anchor older than [`CLOUD_SCROLL_REANCHOR_SECS`] while the
/// layer moves, so the shader's single-wrap unwind of its hourly clock always
/// suffices. A sky that stops its clouds resets the offset to zero, as the
/// reference's does — but not while paused, where the reference skips the
/// whole update and the clouds stay where they were.
fn reanchor_scroll(
    current: ScrollAnchor,
    sky_rate: Vec2,
    paused: bool,
    elapsed: f32,
) -> Option<ScrollAnchor> {
    let rate = if paused { Vec2::ZERO } else { sky_rate };
    let overdue = elapsed - current.at > CLOUD_SCROLL_REANCHOR_SECS;
    if rate == current.rate && !(overdue && rate != Vec2::ZERO) {
        return None;
    }
    let dt_anchor = elapsed - current.at;
    // Per-component `f32` arithmetic (the glam vector operators trip the
    // workspace `arithmetic_side_effects` lint).
    let accumulated = Vec2::new(
        current.base.x + current.rate.x * dt_anchor,
        current.base.y + current.rate.y * dt_anchor,
    );
    let base = if sky_rate == Vec2::ZERO && !paused {
        Vec2::ZERO
    } else {
        accumulated
    };
    Some(ScrollAnchor {
        rate,
        base,
        at: elapsed,
    })
}

/// Fold the current environment + camera altitude into the cloud material,
/// accumulate the cloud scroll, and (re)request the sky's cloud-noise texture
/// boosted.
pub(crate) fn drive_clouds(
    time: Res<Time>,
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    environment: Res<EnvironmentState>,
    mut state: ResMut<CloudState>,
    stores: BackdropStores<CloudMaterial>,
    sky_dome: SkyDomeMaterial,
    mut dome: Query<&mut Visibility, With<CloudDome>>,
) {
    let BackdropStores {
        mut materials,
        mut textures,
    } = stores;
    let altitude = camera.single().map_or(0.0, |camera| camera.translation().y);
    let position = day_position(&environment);
    let Some(sky) = environment.sky_at(altitude, position) else {
        return;
    };

    // The frame's light, shared with `drive_sky` rather than recomputed here — it
    // used to be a verbatim copy. See `ResolvedSky`.
    let resolved = resolve_sky(&sky);

    // The cloud scroll (`LLEnvironment::updateCloudScroll`) is integrated
    // GPU-side from `globals.time`; the CPU only maintains the anchor
    // (`reanchor_scroll`), which a paused layer holds still.
    let [rate_x, rate_y] = sky.cloud_scroll_rate;
    let rate = if rate_x == 0.0 && rate_y == 0.0 {
        Vec2::ZERO
    } else {
        // Per-component `f32` arithmetic (the glam vector operators trip the
        // workspace `arithmetic_side_effects` lint).
        Vec2::new(rate_x / CLOUD_SCROLL_DIVISOR, rate_y / CLOUD_SCROLL_DIVISOR)
    };
    let current = ScrollAnchor {
        rate: state.scroll_rate,
        base: state.scroll_base,
        at: state.scroll_anchor_elapsed,
    };
    if let Some(next) = reanchor_scroll(
        current,
        rate,
        environment.cloud_scroll_paused(),
        time.elapsed_secs(),
    ) {
        state.scroll_base = next.base;
        state.scroll_rate = next.rate;
        state.scroll_anchor_elapsed = next.at;
        state.scroll_ref_time = time.elapsed_wrapped().as_secs_f32();
    }

    // Compare-then-`get_mut` (the texture_anim idiom): with a static sky and a
    // stable anchor the params are identical every frame, so a steadily
    // scrolling cloud layer re-prepares nothing — and with a live day cycle they
    // are identical between day-cycle sampling steps (`DAY_POSITION_STEPS`),
    // which is the only reason this float-equality compare ever holds on a grid.
    let params = cloud_params(
        &sky,
        resolved.lightnorm,
        resolved.sun_up_factor,
        resolved.glow_factor,
        state.scroll_ref_time,
        state.scroll_rate,
        state.scroll_base,
    );
    if materials
        .get(&state.material)
        .is_some_and(|material| material.params != params)
        && let Some(mut material) = materials.get_mut(&state.material)
    {
        material.params = params;
    }

    // The sky dome's inputs, so the shader knows the encoded sky each cloud is
    // mixed with (its colour pipeline, overrides included, is the dome's).
    if let Some(dome) = sky_dome.materials.get(&sky_dome.state.material)
        && materials.get(&state.material).is_some_and(|material| {
            dome_inputs_differ(dome, &material.sky, &material.rainbow, &material.halo)
        })
        && let Some(mut material) = materials.get_mut(&state.material)
    {
        material.sky = dome.params;
        material.rainbow = dome.rainbow.clone();
        material.halo = dome.halo.clone();
    }

    // A frame that names no cloud noise has no clouds — the reference binds no
    // noise for a nil id and skips the cloud pass without one
    // (`LLVOSky::setCloudNoiseTextures`, `LLDrawPoolWLSky::renderSkyClouds`). It
    // is not a fallback to the built-in noise, which the default sky names
    // explicitly instead. `set_if_neq`: a fixed sky must not re-extract the dome.
    if let Ok(mut visibility) = dome.single_mut() {
        visibility.set_if_neq(visible_if(sky.cloud_texture.is_some()));
    }

    // Fetch the sky's cloud-noise texture boosted so it resolves ahead of
    // ordinary faces. Only on a key change — the boost request is persistent in
    // the store.
    if state.cloud_key != sky.cloud_texture {
        if let Some(key) = sky.cloud_texture {
            textures.request_boosted(key, SKY_BOOST_PRIORITY);
        }
        state.cloud_key = sky.cloud_texture;
    }

    // Opt-in cloud-param diagnostic (`SL_VIEWER_LOG_CLOUDS`): dump the EEP cloud
    // settings + the resolved cloud-noise texture id so a live aditi session can be
    // compared against Firestorm (R18 — the cloud distribution mismatch). Throttled
    // to ~2 s; purely a log, no rendering effect.
    if time.elapsed_secs() >= state.next_log_at && log_clouds() {
        state.next_log_at = time.elapsed_secs() + 2.0;
        let pd1 = sky.cloud_pos_density1;
        let pd2 = sky.cloud_pos_density2;
        info!(
            "cloud params: texture={:?} scale={:.4} \
             pos_density1=({:.4},{:.4},{:.4}) pos_density2=({:.4},{:.4},{:.4}) \
             variance={:.4} scroll_rate=[{:.4},{:.4}] shadow={:.4} \
             color=({:.3},{:.3},{:.3})",
            sky.cloud_texture,
            sky.cloud_scale,
            pd1.position_x(),
            pd1.position_y(),
            pd1.density(),
            pd2.position_x(),
            pd2.position_y(),
            pd2.density(),
            sky.cloud_variance,
            sky.cloud_scroll_rate[0],
            sky.cloud_scroll_rate[1],
            sky.cloud_shadow,
            sky.cloud_color.red(),
            sky.cloud_color.green(),
            sky.cloud_color.blue(),
        );
    }
}

/// Swap a decoded cloud-noise texture into the cloud material when its id resolves.
pub(crate) fn apply_cloud_textures(
    mut decoded: MessageReader<TextureDecoded>,
    state: Res<CloudState>,
    store: Res<DecodedTextures>,
    mut materials: ResMut<Assets<CloudMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for &TextureDecoded(id) in decoded.read() {
        if state.cloud_key != Some(id) {
            continue;
        }
        let Some(decoded) = store.get(id) else {
            // The fetch/decode failed; the layer keeps its (transparent) placeholder.
            if log_clouds() {
                warn!("cloud texture {id:?} fetch/decode FAILED (using placeholder)");
            }
            continue;
        };
        if log_clouds() {
            info!(
                "cloud texture {id:?} decoded ({}x{}, {} components)",
                decoded.width, decoded.height, decoded.components
            );
        }
        let handle = images.add(upload_decoded(decoded, CLOUD_NOISE_UPLOAD));
        if let Some(mut material) = materials.get_mut(&state.material) {
            // Both noise slots share the id until the day cycle (P22.6) drives a
            // separate next-frame texture and the blend factor between them.
            material.cloud_noise = handle.clone();
            material.cloud_noise_next = handle;
        }
    }
}

/// How the cloud-noise texture is uploaded: **linear**
/// ([`TextureUpload::DATA`]), because the noise is *data*, not colour (R18).
///
/// `clouds.wesl` ports `cloudsF.glsl`, whose density term is
/// `cloudNoise(uv).x - 0.5` on the raw byte values — the reference binds the
/// noise as a plain `GL_RGBA8` texture (`llvosky.cpp` even calls
/// `setExplicitFormat(GL_RGBA8, GL_RGBA)`) and its shader has no
/// `srgb_to_linear`. Uploading it as a picture had the GPU sRGB-decode every
/// sample, pushing a mid-gray byte 128 down to 0.216: with the default cloud
/// texture only ~9% of texels cleared the `alpha1 > 0` density threshold instead
/// of ~46%, and the survivors clustered in a few isolated blobs — the "clouds in
/// one quadrant, rest empty" defect.
const CLOUD_NOISE_UPLOAD: TextureUpload = TextureUpload::DATA;

/// Startup: build the star-quad mesh, spawn the star field (with its material,
/// initially hidden until an environment selects a sky frame), and register
/// [`StarState`].
pub(crate) fn setup_stars(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StarMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let placeholder = images.add(placeholder_image());
    let material = materials.add(StarMaterial {
        params: StarParams {
            custom_alpha: 0.0,
            reserved: Vec3::ZERO,
        },
        diffuse: placeholder.clone(),
        // `drive_stars` mirrors the sky dome's inputs in from its first frame.
        sky: default_sky_params(),
        rainbow: placeholder.clone(),
        halo: placeholder,
    });
    commands.spawn((
        Mesh3d(meshes.add(build_star_mesh())),
        MeshMaterial3d(material.clone()),
        Transform::default(),
        Visibility::Hidden,
        // The star field never casts shadows (like the sky / cloud domes).
        NotShadowCaster,
        StarField,
        // A sky backdrop, for the same reason as the cloud dome: `drive_stars` keeps
        // the field centred on the camera.
        SkyBackdrop::Stars,
        environment_render_layers(),
    ));
    commands.insert_resource(StarState {
        material,
        star_key: None,
    });
}

/// The sky dome's material, read-only, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): [`drive_stars`] and
/// [`drive_clouds`] mirror its inputs into their materials, since a star is added
/// to, and a cloud mixed with, the encoded sky behind it.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SkyDomeMaterial<'w> {
    /// Which material is the dome's.
    state: Res<'w, SkyState>,
    /// The sky materials.
    materials: Res<'w, Assets<SkyMaterial>>,
}

/// The stores a backdrop drawn over the sky dome (the star field, the cloud
/// layer) is painted through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): its material and the texture
/// manager its maps are fetched through.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct BackdropStores<'w, M: Material> {
    /// The backdrop's materials.
    materials: ResMut<'w, Assets<M>>,
    /// The texture manager the backdrop's maps are fetched through.
    textures: ResMut<'w, TextureManager>,
}

/// Whether a material's copy of the sky dome's inputs (`sky`, `rainbow`, `halo`)
/// is out of date against the dome's own material.
fn dome_inputs_differ(
    dome: &SkyMaterial,
    sky: &SkyParams,
    rainbow: &Handle<Image>,
    halo: &Handle<Image>,
) -> bool {
    *sky != dome.params || *rainbow != dome.rainbow || *halo != dome.halo
}

/// Centre and slowly rotate the star field on the camera, fold the active sky
/// frame's `star_brightness` and the sky dome's inputs into the material, show /
/// hide the field, and (re)request the sky's bloom texture boosted.
pub(crate) fn drive_stars(
    time: Res<Time>,
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    environment: Res<EnvironmentState>,
    mut state: ResMut<StarState>,
    stores: BackdropStores<StarMaterial>,
    sky_dome: SkyDomeMaterial,
    mut field: Query<(&mut Transform, &mut Visibility), With<StarField>>,
) {
    let BackdropStores {
        mut materials,
        mut textures,
    } = stores;
    let Ok(camera) = camera.single() else {
        return;
    };
    let camera_pos = camera.translation();
    let position = day_position(&environment);
    let Some(sky) = environment.sky_at(camera_pos.y, position) else {
        return;
    };

    // The reference `custom_alpha` = `star_brightness / 500` (clamped); below the
    // `0.001` threshold the reference skips the pass, so hide the field.
    let custom_alpha = (sky.star_brightness / STAR_BRIGHTNESS_DIVISOR).min(1.0);
    let visible = custom_alpha >= STAR_ALPHA_THRESHOLD;
    let elapsed = time.elapsed_secs();

    if let Ok((mut transform, mut vis)) = field.single_mut() {
        vis.set_if_neq(visible_if(visible));
        // Keep the field centred on the camera and rotate it slowly about the up
        // axis (the reference `rotatef(gFrameTimeSeconds * 0.01, …)`, in degrees).
        // Only while visible, and with the angle quantised to coarse steps: at
        // 0.01°/s the continuous rotation moved sub-texel per frame but still
        // marked the Transform changed every frame; a 0.05° step (one write per
        // ~5 s) is far below what the eye can pick out on a star field while the
        // Transform settles between steps. (The twinkle animates GPU-side from
        // `globals.time`, so a still Transform does not freeze the stars.)
        if visible {
            let angle_deg = (elapsed * STAR_ROTATION_RATE_DEG / STAR_ROTATION_STEP_DEG).floor()
                * STAR_ROTATION_STEP_DEG;
            transform.set_if_neq(Transform {
                translation: camera_pos,
                rotation: Quat::from_rotation_y(angle_deg.to_radians()),
                scale: Vec3::ONE,
            });
        }
    }

    // Compare-then-`get_mut`: the material is only re-prepared when the fold's
    // brightness actually changed (the twinkle no longer lives in the params).
    if materials
        .get(&state.material)
        .is_some_and(|material| material.params.custom_alpha.to_bits() != custom_alpha.to_bits())
        && let Some(mut material) = materials.get_mut(&state.material)
    {
        material.params.custom_alpha = custom_alpha;
    }

    // The sky dome's inputs, so the shader knows the encoded sky each star is
    // added to. The same compare-then-`get_mut`: the dome's material only changes
    // when `drive_sky` or `apply_sky_textures` wrote it, so neither does this one.
    if let Some(dome) = sky_dome.materials.get(&sky_dome.state.material)
        && materials.get(&state.material).is_some_and(|material| {
            dome_inputs_differ(dome, &material.sky, &material.rainbow, &material.halo)
        })
        && let Some(mut material) = materials.get_mut(&state.material)
    {
        material.sky = dome.params;
        material.rainbow = dome.rainbow.clone();
        material.halo = dome.halo.clone();
    }

    // Fetch the sky's bloom texture boosted (the sky frame's own, or the reference
    // built-in) so it resolves ahead of ordinary faces. Only on a key change —
    // the boost request is persistent in the store.
    let star_key = sky
        .bloom_texture
        .unwrap_or_else(|| TextureKey::from(sl_client_bevy::DEFAULT_BLOOM_TEXTURE));
    if state.star_key != Some(star_key) {
        textures.request_boosted(star_key, SKY_BOOST_PRIORITY);
        state.star_key = Some(star_key);
    }
}

/// Swap the decoded bloom texture into the star material when its id resolves.
pub(crate) fn apply_star_textures(
    mut decoded: MessageReader<TextureDecoded>,
    state: Res<StarState>,
    store: Res<DecodedTextures>,
    mut materials: ResMut<Assets<StarMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for &TextureDecoded(id) in decoded.read() {
        if state.star_key != Some(id) {
            continue;
        }
        let Some(decoded) = store.get(id) else {
            // The fetch/decode failed; the field keeps its (transparent) placeholder.
            continue;
        };
        let handle = images.add(upload_decoded(decoded, TextureUpload::WORLD_COLOR));
        if let Some(mut material) = materials.get_mut(&state.material) {
            material.diffuse = handle;
        }
    }
}

/// The reference `LLVOWLSky::calcPhi` stack-angle distribution: maps a normalised
/// stack parameter `t` (`0` at the zenith, `1` at the dome edge) to a polar angle
/// `φ ∈ [0, π/8]` measured from the zenith, biased toward the edge. This is why the
/// cloud dome is a shallow **overhead cap** (its edge sits ~22.5° from straight up),
/// so clouds concentrate overhead and never reach the horizon — the key to
/// avoiding the near-horizon smear (R18) the per-fragment full-sphere projection
/// produced.
fn calc_cloud_phi(t: f32) -> f32 {
    let mut x = t * t; // t²
    x = x * x; // t⁴
    x = 1.0 - x; // 1 − t⁴
    x = x * x; // (1 − t⁴)²
    x = 1.0 - x; // 1 − (1 − t⁴)²
    core::f32::consts::FRAC_PI_8 * x
}

/// Build the cloud-dome mesh: a faithful port of the reference `LLVOWLSky` sky-dome
/// tessellation used for clouds (`buildStripsBuffer`). A grid of
/// `CLOUD_DOME_STACKS`×`CLOUD_DOME_SLICES` vertices over the zenith cap
/// (`calc_cloud_phi`), each carrying the reference **baked** planar cloud
/// texcoord `((-z0 + 1) / 2, (-x0 + 1) / 2)` of its unit dome direction.
/// `clouds.wesl` samples the cloud texture through this interpolated UV, so the
/// projection matches the reference instead of being derived per fragment across
/// a full sphere.
///
/// `x0`, `y0` and `z0` are in the reference's **dome frame**, which is not Bevy's.
/// `renderDome` turns the dome 120° about `(1, 1, 1)` before drawing it, so its
/// `x` is north, `y` up and `z` east; the vertices are then written out in Bevy's
/// `(east, up, south)` as `(z0, y0, -x0)`. Building the texcoord from Bevy's axes
/// instead turns the whole layer a quarter-turn about the zenith: the noise is laid
/// out on other ground, and a west wind carries the clouds north
/// (`viewer-cloud-noise-scale-divergence`).
#[must_use]
pub fn build_cloud_dome_mesh() -> Mesh {
    let stride = CLOUD_DOME_SLICES.saturating_add(1);
    let vert_count = CLOUD_DOME_STACKS.saturating_add(1).saturating_mul(stride);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(vert_count);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(vert_count);
    let mut indices: Vec<u32> = Vec::new();

    // The camera sits this high inside the dome (`getCamHeight`); baking it into
    // the vertices (lowering the dome by `cam_height`) means the camera-centred
    // dome entity sees the `[0, π/8]` cap wrapped down over the whole sky, and the
    // vertex position is already camera-relative for the shader's lighting `rel_pos`.
    let cam_height = CLOUD_DOME_RADIUS * CLOUD_DOME_OFFSET;

    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "small stack/slice counts, exactly representable as f32"
    )]
    let stacks_f = CLOUD_DOME_STACKS as f32;
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "small stack/slice counts, exactly representable as f32"
    )]
    let slices_f = CLOUD_DOME_SLICES as f32;

    for i in 0..=CLOUD_DOME_STACKS {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "small stack index, exactly representable as f32"
        )]
        let t = i as f32 / stacks_f;
        let phi = calc_cloud_phi(t);
        let (sin_phi, cos_phi) = (phi.sin(), phi.cos());
        for j in 0..=CLOUD_DOME_SLICES {
            #[expect(
                clippy::cast_precision_loss,
                clippy::as_conversions,
                reason = "small slice index, exactly representable as f32"
            )]
            let theta = std::f32::consts::TAU * (j as f32 / slices_f);
            let (sin_theta, cos_theta) = (theta.sin(), theta.cos());
            // Unit dome direction in the reference's dome frame: x0 north, y0 up,
            // z0 east.
            let x0 = sin_phi * cos_theta;
            let y0 = cos_phi;
            let z0 = sin_phi * sin_theta;
            // Into Bevy's (east, up, south).
            positions.push([
                z0 * CLOUD_DOME_RADIUS,
                y0 * CLOUD_DOME_RADIUS - cam_height,
                -x0 * CLOUD_DOME_RADIUS,
            ]);
            // The reference baked planar texcoord (`buildStripsBuffer`):
            // `((-z0 + 1) / 2, (-x0 + 1) / 2)`, expressed as midpoints.
            uvs.push([f32::midpoint(-z0, 1.0), f32::midpoint(-x0, 1.0)]);
        }
    }

    for i in 0..CLOUD_DOME_STACKS {
        let row = i.saturating_mul(stride);
        let next_row = row.saturating_add(stride);
        for j in 0..CLOUD_DOME_SLICES {
            let a = u32::try_from(row.saturating_add(j)).unwrap_or(u32::MAX);
            let b = a.saturating_add(1);
            let c = u32::try_from(next_row.saturating_add(j)).unwrap_or(u32::MAX);
            let d = c.saturating_add(1);
            // Two triangles per grid cell; cloud material disables back-face
            // culling, so winding is immaterial.
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

/// Build the star-field mesh: `STAR_COUNT` small camera-facing quads scattered
/// over the upper hemisphere of a sphere of radius [`STAR_DOME_RADIUS`], each with
/// a per-star near-white colour (the reference `LLVOWLSky::initStars` /
/// `updateStarGeometry`). Deterministic (fixed-seed PRNG) so the field is stable
/// across runs.
#[must_use]
pub fn build_star_mesh() -> Mesh {
    let mut rng = StarRng::new(STAR_RNG_SEED);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(STAR_COUNT.saturating_mul(4));
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(STAR_COUNT.saturating_mul(4));
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(STAR_COUNT.saturating_mul(4));
    let mut indices: Vec<u32> = Vec::with_capacity(STAR_COUNT.saturating_mul(6));

    for i in 0..STAR_COUNT {
        // A random direction on the upper hemisphere (Bevy Y up): the reference
        // `initStars` picks `x,y ∈ [-0.5, 0.5)`, `z ∈ [0, 0.5)` (Second Life up),
        // which maps to Bevy `x,z ∈ [-0.5, 0.5)`, `y ∈ [0, 0.5)`.
        let x = rng.frand() - 0.5;
        let z = rng.frand() - 0.5;
        let y = rng.frand() * 0.5;
        let dir = Vec3::new(x, y, z).normalize_or(Vec3::Y);
        let centre = scale3(dir, STAR_DOME_RADIUS);

        // Quad basis (the reference `at % up` / `at % left`): a stable pair
        // orthogonal to the view direction. Seed with a different axis near the
        // zenith so the cross products stay well-conditioned.
        let seed = if dir.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        let left = dir.cross(seed).normalize_or(Vec3::X);
        let up = dir.cross(left).normalize_or(Vec3::Z);
        // Per-star size (the reference `sc = 16 + frand * 20`, at its 15000 m dome),
        // scaled down to our nearer dome so the *angular* size matches the reference.
        let sc = (16.0 + rng.frand() * 20.0) * (STAR_DOME_RADIUS / REFERENCE_DOME_RADIUS);
        let left = scale3(left, sc);
        let up = scale3(up, sc);

        // The four quad corners (the reference winds `star`, `star+up`,
        // `star+left+up`, `star+left`).
        let c0 = centre;
        let c1 = add3(centre, up);
        let c2 = add3(add3(centre, left), up);
        let c3 = add3(centre, left);
        positions.push(c0.to_array());
        positions.push(c1.to_array());
        positions.push(c2.to_array());
        positions.push(c3.to_array());

        // Matching corner UVs (the reference `(1,0) (1,1) (0,1) (0,0)`).
        uvs.push([1.0, 0.0]);
        uvs.push([1.0, 1.0]);
        uvs.push([0.0, 1.0]);
        uvs.push([0.0, 0.0]);

        // Per-star colour: a near-white with a little red / blue variance (the
        // reference `0.75 + frand * 0.25` on red and blue, green `1.0`).
        let red = 0.75 + rng.frand() * 0.25;
        let blue = 0.75 + rng.frand() * 0.25;
        let color = [red, 1.0, blue, 1.0];
        colors.push(color);
        colors.push(color);
        colors.push(color);
        colors.push(color);

        // Two triangles per quad. The base index is `i * 4`, computed without a
        // panicking multiply so the workspace lints stay happy.
        let base = u32::try_from(i.saturating_mul(4)).unwrap_or(u32::MAX);
        indices.push(base);
        indices.push(base.saturating_add(1));
        indices.push(base.saturating_add(2));
        indices.push(base);
        indices.push(base.saturating_add(2));
        indices.push(base.saturating_add(3));
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Component-wise `a + b`, avoiding the glam `+` operator (which trips the
/// workspace `arithmetic_side_effects` lint).
fn add3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// Component-wise `a * s`, avoiding the glam `*` operator (as [`add3`]).
fn scale3(a: Vec3, s: f32) -> Vec3 {
    Vec3::new(a.x * s, a.y * s, a.z * s)
}

/// A tiny deterministic PRNG (SplitMix64) standing in for the reference viewer's
/// `ll_frand`, so the star field is reproducible across runs without pulling in an
/// RNG dependency.
struct StarRng(u64);

impl StarRng {
    /// Seed the generator.
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64-bit SplitMix64 output.
    const fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A pseudo-random `f32` in `[0, 1)` (the reference `ll_frand`), from the top
    /// 24 mantissa-worth of bits.
    fn frand(&mut self) -> f32 {
        let bits = self.next_u64() >> 40;
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "24-bit value, exactly representable as f32; scaled to [0, 1)"
        )]
        let value = bits as f32 / 16_777_216.0_f32;
        value
    }
}

/// Build the billboard transform for a heavenly-body disc: a camera-facing quad
/// at `DISC_DISTANCE` along `dir`, oriented and sized like the reference
/// `LLVOSky::updateHeavenlyBodyGeometry` (with its near-horizon enlargement).
#[must_use]
pub fn disc_transform(camera_pos: Vec3, dir: Vec3, scale: f32, disk_radius: f32) -> Transform {
    // Component-wise so the workspace `arithmetic_side_effects` lint (which fires on
    // the glam vector operators) stays happy: `camera_pos + dir * DISC_DISTANCE`.
    let translation = Vec3::new(
        camera_pos.x + dir.x * DISC_DISTANCE,
        camera_pos.y + dir.y * DISC_DISTANCE,
        camera_pos.z + dir.z * DISC_DISTANCE,
    );

    // Billboard basis: `right = dir × up`, `up = right × dir` (the reference's
    // `hb_right` / `hb_up`, with Second Life up = Bevy `y`), and the quad's `+z`
    // normal facing back toward the camera (`-dir`). Seed with `z` near the zenith
    // so the cross products stay well-conditioned.
    let seed = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    let right = dir.cross(seed).normalize();
    let up = right.cross(dir).normalize();
    let rotation = Quat::from_mat3(&Mat3::from_cols(
        right,
        up,
        Vec3::new(-dir.x, -dir.y, -dir.z),
    ));

    // Near-horizon enlargement (`enlargm_factor = 1 - dir.z`), then the reference
    // half-extent `scale * distance * factor * disk_radius`.
    let enlarge = 1.0 - dir.y;
    let horiz = 1.0 + enlarge * 0.3;
    let vert = 1.0 + enlarge * 0.2;
    let half = scale * DISC_DISTANCE * HEAVENLY_BODY_FACTOR * disk_radius;

    Transform {
        translation,
        rotation,
        scale: Vec3::new(2.0 * horiz * half, 2.0 * vert * half, 1.0),
    }
}

/// [`Visibility::Visible`] when `up`, else [`Visibility::Hidden`].
const fn visible_if(up: bool) -> Visibility {
    if up {
        Visibility::Visible
    } else {
        Visibility::Hidden
    }
}

/// The sky's colour-pipeline pair for `sky` under the app's `overrides`: the
/// linearisation switch (`1.0`, the reference's, unless an A/B run turns it
/// off to isolate what it does — including to what the reflection-probe capture
/// reads of the sky) and the "fake HDR" scale (`SKY_HDR_SCALE`: the value the
/// reference computes from the frame, [`SkySettings::sky_hdr_scale`] —
/// `sqrt(gamma) * 2` for an EEP reflection-probe-ambiance sky, `1.0` for a
/// legacy / classic-mode sky — unless the run forces one).
///
/// The forced scale exists so the EEP blow-out path can be exercised on *any*
/// grid: the default aditi and OpenSim regions serve legacy skies (scale `1.0`,
/// a no-op), so without it there is no on-grid way to see the sun disc, clouds,
/// and sky expand into HDR.
fn colour_pipeline(sky: &SkySettings, overrides: &SkyOverrides) -> (f32, f32) {
    let linearize = if overrides.linearize_disabled {
        0.0
    } else {
        1.0
    };
    let hdr_scale = overrides.hdr_scale.unwrap_or_else(|| sky.sky_hdr_scale());
    (linearize, hdr_scale)
}

/// Build the sky-shader uniform block from a sky frame plus the per-frame light
/// direction, day/night factor, and glow factor, with the reference's colour
/// pipeline; a system applies the app's overrides to it
/// ([`overridden_sky_params`]).
fn sky_params(
    sky: &SkySettings,
    lightnorm: Vec3,
    sun_up_factor: f32,
    glow_factor: f32,
) -> SkyParams {
    let (sunlight, moonlight) = shader_light_colors(sky);
    let (linearize, sky_hdr_scale) = colour_pipeline(sky, &SkyOverrides::default());
    SkyParams {
        lightnorm,
        sun_up_factor,
        sunlight_color: sunlight,
        haze_horizon: sky.haze_horizon,
        moonlight_color: moonlight,
        haze_density: sky.haze_density,
        ambient_color: Vec3::from_array(color_rgb(sky.ambient)),
        cloud_shadow: sky.cloud_shadow,
        blue_horizon: Vec3::from_array(color_rgb(sky.blue_horizon)),
        density_multiplier: sky.density_multiplier,
        blue_density: Vec3::from_array(color_rgb(sky.blue_density)),
        distance_multiplier: sky.distance_multiplier,
        glow: glow_vec(sky.glow),
        max_y: sky.max_y,
        sun_moon_glow_factor: glow_factor,
        moisture_level: sky.moisture_level,
        droplet_radius: sky.droplet_radius,
        ice_level: sky.ice_level,
        linearize,
        sky_hdr_scale,
        dome_radius: SKY_DOME_RADIUS,
    }
}

/// The sky uniforms for the built-in legacy default sky, used to seed the
/// material before an environment is selected.
pub(crate) fn default_sky_params() -> SkyParams {
    let sky = SkySettings::legacy_windlight_default("Default");
    sky_params(&sky, Vec3::Y, 1.0, 1.0)
}

/// Build the cloud-shader uniform block from a sky frame plus the per-frame light
/// direction, day/night factor, glow factor, and accumulated scroll offset. The
/// scroll is folded into `cloud_pos_density1` the way the reference
/// `LLSettingsVOSky::applySpecial` does (the x offset negated). The colour
/// pipeline is not here: a cloud pixel is decoded as the sky's, with the dome's
/// inputs `drive_clouds` mirrors into the material.
#[must_use]
pub fn cloud_params(
    sky: &SkySettings,
    lightnorm: Vec3,
    sun_up_factor: f32,
    glow_factor: f32,
    scroll_ref_time: f32,
    scroll_rate: Vec2,
    scroll_base: Vec2,
) -> CloudParams {
    // The cloud shader declares `calculatesAtmospherics` too, so a classic-mode
    // sky overwrites its light colours exactly as it does the sky dome's — see
    // [`shader_light_colors`].
    let (sunlight, moonlight) = shader_light_colors(sky);
    let pd1 = sky.cloud_pos_density1;
    let pd2 = sky.cloud_pos_density2;
    CloudParams {
        lightnorm,
        sun_up_factor,
        sunlight_color: sunlight,
        haze_horizon: sky.haze_horizon,
        moonlight_color: moonlight,
        haze_density: sky.haze_density,
        ambient_color: Vec3::from_array(color_rgb(sky.ambient)),
        cloud_shadow: sky.cloud_shadow,
        blue_horizon: Vec3::from_array(color_rgb(sky.blue_horizon)),
        density_multiplier: sky.density_multiplier,
        blue_density: Vec3::from_array(color_rgb(sky.blue_density)),
        max_y: sky.max_y,
        glow: glow_vec(sky.glow),
        sun_moon_glow_factor: glow_factor,
        cloud_color: Vec3::from_array(color_rgb(sky.cloud_color)),
        cloud_scale: sky.cloud_scale,
        // The scroll is integrated GPU-side (`clouds.wesl` `cloud_scroll`), so
        // the layer position uploads unscrolled.
        cloud_pos_density1: Vec3::new(pd1.position_x(), pd1.position_y(), pd1.density()),
        cloud_variance: sky.cloud_variance,
        cloud_pos_density2: Vec3::new(pd2.position_x(), pd2.position_y(), pd2.density()),
        blend_factor: 0.0,
        scroll_ref_time,
        scroll_rate,
        scroll_base,
    }
}

/// The cloud uniforms for the built-in legacy default sky, used to seed the
/// material before an environment is selected.
pub(crate) fn default_cloud_params() -> CloudParams {
    let sky = SkySettings::legacy_windlight_default("Default");
    cloud_params(&sky, Vec3::Y, 1.0, 1.0, 0.0, Vec2::ZERO, Vec2::ZERO)
}

/// The sky uniforms `params` with `sky`'s colour pipeline under the app's
/// `overrides` ([`colour_pipeline`]).
fn overridden_sky_params(
    params: SkyParams,
    sky: &SkySettings,
    overrides: &SkyOverrides,
) -> SkyParams {
    let (linearize, sky_hdr_scale) = colour_pipeline(sky, overrides);
    SkyParams {
        linearize,
        sky_hdr_scale,
        ..params
    }
}

/// The scene lighting derived from a sky frame — the reference
/// `LLSettingsSky::calculateLightSettings`. The atmosphere attenuates the sun /
/// moon diffuse by altitude and Beer's-law transmittance; the ambient is the
/// sky's own ambient colour.
struct LightSettings {
    /// The sun's atmospheric diffuse colour (the scene light by day).
    sun_diffuse: [f32; 3],
    /// The moon's atmospheric diffuse colour (the scene light by night).
    moon_diffuse: [f32; 3],
    /// The sky's total ambient colour.
    total_ambient: [f32; 3],
}

/// Port of `LLSettingsSky::calculateLightSettings`. `light_up` is the up
/// component of the active light direction (the reference's `lightnorm.z`), and
/// `moon_up` selects the moon-brightness factor. The colour arithmetic stays in
/// per-component `f32` (the workspace `arithmetic_side_effects` lint fires on the
/// glam vector operators).
fn calculate_light_settings(sky: &SkySettings, light_up: f32, moon_up: bool) -> LightSettings {
    let sunlight = color_alpha_rgb(sky.sunlight_color);
    let ambient = color_rgb(sky.ambient);
    let blue_density = color_rgb(sky.blue_density);
    let haze_density = sky.haze_density;
    let density_multiplier = sky.density_multiplier;
    let max_y = sky.max_y;

    // Attenuation (per channel) and Beer's-law transmittance over `max_y`.
    let light_atten = [
        (blue_density[0] + haze_density * 0.25) * density_multiplier * max_y,
        (blue_density[1] + haze_density * 0.25) * density_multiplier * max_y,
        (blue_density[2] + haze_density * 0.25) * density_multiplier * max_y,
    ];
    let transmittance = [
        (-(blue_density[0] + haze_density) * density_multiplier * max_y).exp(),
        (-(blue_density[1] + haze_density) * density_multiplier * max_y).exp(),
        (-(blue_density[2] + haze_density) * density_multiplier * max_y).exp(),
    ];

    // Altitude term: reciprocal of the light's up component (clamped away from 0),
    // so a low sun is attenuated far more than one overhead.
    let mut lighty = light_up.abs();
    if lighty >= LIGHT_UP_LIMIT {
        lighty = 1.0 / lighty;
    }
    lighty = lighty.max(LIGHT_UP_LIMIT);

    let sun_diffuse = [
        sunlight[0] * (-light_atten[0] * lighty).exp() * transmittance[0],
        sunlight[1] * (-light_atten[1] * lighty).exp() * transmittance[1],
        sunlight[2] * (-light_atten[2] * lighty).exp() * transmittance[2],
    ];

    // Moon shares the sunlight colour, scaled by moon brightness.
    let moon_brightness = if moon_up { sky.moon_brightness } else { 0.001 };
    let moon_diffuse = [
        sunlight[0] * (-light_atten[0] * lighty).exp() * transmittance[0] * moon_brightness,
        sunlight[1] * (-light_atten[1] * lighty).exp() * transmittance[1] * moon_brightness,
        sunlight[2] * (-light_atten[2] * lighty).exp() * transmittance[2] * moon_brightness,
    ];

    LightSettings {
        sun_diffuse,
        moon_diffuse,
        total_ambient: ambient,
    }
}

/// The number of sampling steps the day cycle is quantised to — the day-position
/// counterpart of [`snap_shadow_direction`]'s angular grid, and the reason every
/// write-on-change guard downstream of the sky actually holds on a live grid.
///
/// The environment is sampled at a *continuously* advancing day position, so
/// without a grid `blended_sky_settings` synthesises a slightly different frame
/// every frame, every value derived from it differs in its last bits, and every
/// float-equality guard below it — the sky / cloud / star / water material
/// compare-then-`get_mut`, and the surface-lighting texture's texel compare —
/// fires on every frame forever. Rounding the position down to a grid holds the sampled frame
/// **bit-identical** across the frames whose true position falls in one cell, so
/// those guards hold between steps and the scene settles.
///
/// The step is a fraction of the day rather than a fixed number of seconds
/// because what must stay imperceptible is how far the sun *moves* per step, and
/// that is `360° / steps` whatever the region's day length: a region running a
/// five-minute day rotates its sun 48× faster than Second Life's four-hour one,
/// and gets 48× more frequent samples out of the same grid. At 32768 steps one
/// step turns the sun by 0.011°, below the ~0.014° the shadow-caster direction is
/// already snapped to (`1 / SHADOW_MAP_SIZE` radians), so the day cycle steps no
/// more coarsely than the light direction the renderer already quantises — while
/// a four-hour day resamples every 0.44 s instead of every frame.
///
/// Crate-visible rather than module-private so `crate::day_cycle_fixture` can
/// size its per-frame step as a fraction of one cell, which is the unit its
/// assertions are stated in.
pub(crate) const DAY_POSITION_STEPS: f64 = 32768.0;

/// The normalised day-cycle position (`0.0..=1.0`) for the current region time,
/// the reference `LLEnvironment::convert_time_to_position`: `fmod(now +
/// day_offset, day_length) / day_length` over the Unix clock, quantised to
/// `DAY_POSITION_STEPS` (32768) steps per day so the sampled environment settles
/// between steps. The constant stays crate-private — this function is public
/// because the scene dump reports the position it returns, not to publish the
/// tuning.
///
/// A pinned position ([`EnvironmentState::pinned_day_position`], from the
/// `SL_VIEWER_SKY_DAY_POSITION` override in `RenderOverrides`) wins instead, so
/// the offline screenshot harness can inspect any point in the day (e.g. midday)
/// regardless of the wall clock. A pinned position is already stable, so it is
/// honoured exactly rather than rounded to the grid.
#[must_use]
pub fn day_position(environment: &EnvironmentState) -> f32 {
    if let Some(position) = environment.pinned_day_position {
        return position;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    quantised_day_position(
        now,
        environment.settings.day_length,
        environment.settings.day_offset,
    )
}

/// [`day_position`] without the clock and the debug override: the normalised
/// position of `now` (seconds since the Unix epoch) in a `day_length`-second day
/// phase-shifted by `day_offset`, rounded down to the [`DAY_POSITION_STEPS`]
/// grid.
pub(crate) fn quantised_day_position(now: f64, day_length: i32, day_offset: i32) -> f32 {
    // The wrap must be in f64 (the Unix clock overflows f32's integer precision);
    // the result is a normalised fraction in `0.0..1.0`, so narrowing to f32 loses
    // only sub-epsilon precision — and a grid step is a power of two, so the
    // quantised fraction is exact in both widths.
    let day_length = f64::from(day_length.max(1));
    let day_offset = f64::from(day_offset);
    let position = (now + day_offset).rem_euclid(day_length) / day_length;
    let stepped = (position * DAY_POSITION_STEPS).floor() / DAY_POSITION_STEPS;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "a normalised 0.0..1.0 day fraction; the wrap needs f64 but the result fits f32"
    )]
    let fraction = stepped as f32;
    fraction
}

/// A Second Life [`SlColor`] as a linear RGB triple.
const fn color_rgb(color: SlColor) -> [f32; 3] {
    [color.red(), color.green(), color.blue()]
}

/// A Second Life [`ColorAlpha`] as a linear RGB triple (dropping alpha).
const fn color_alpha_rgb(color: ColorAlpha) -> [f32; 3] {
    [color.red(), color.green(), color.blue()]
}

/// The glow shaping vector as a Bevy [`Vec3`] (`size`, unused middle, `focus`).
const fn glow_vec(glow: Glow) -> Vec3 {
    Vec3::new(glow.size(), glow.reserved(), glow.focus())
}

/// A 1×1 transparent-black placeholder [`Image`] for an overlay texture still in
/// flight.
#[must_use]
pub fn placeholder_image() -> Image {
    Image::new(
        Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0, 0, 0, 0],
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    )
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]

    use super::{
        AMBIENT_BRIGHTNESS_SCALE, CLOUD_DOME_RADIUS, CLOUD_DOME_SLICES, DAY_POSITION_STEPS,
        SHADOW_MAP_SIZE, build_cloud_dome_mesh, disc_drawn, quantised_day_position, resolve_sky,
        shader_light_colors, sky_ambient_light, snap_shadow_direction,
    };
    use bevy::math::Vec3;
    use bevy::mesh::{Mesh, VertexAttributeValues};
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::TextureKey;
    use sl_client_bevy::azimuth_altitude_to_rotation;
    use sl_client_bevy::{EnvironmentSettings, SkyLighting, SkyLightingMode};
    use sl_viewer_kit::sky_presets::{MIDDAY, MIDNIGHT, SUNRISE, SUNSET, sky_settings_from};

    // The region on a live four-hour day cycle these tests sample. It lives in
    // `crate::day_cycle_fixture`, where the app that steps it does: the pure
    // assertions here and the app-level ones there have to be sampling the same
    // cycle or neither says anything about the other.
    use crate::day_cycle_fixture::moving_day_cycle;

    /// The surface lighting `drive_sky` would write at `now` (seconds since the
    /// Unix epoch) for a ground-level camera. `None` only if the cycle defines no
    /// sky frame at all, which the assertions rule out.
    fn lighting_at(settings: &EnvironmentSettings, now: f64) -> Option<SkyLighting> {
        let position = quantised_day_position(now, settings.day_length, settings.day_offset);
        let sky = settings.blended_sky_settings(0.0, position)?;
        Some(resolve_sky(&sky).surface_lighting)
    }

    /// The texture write in `drive_sky` is guarded by texel equality, and every
    /// miss re-uploads the texture every lit surface samples. Under a live day
    /// cycle sampled at the wall clock it would miss on every frame; sampling the
    /// quantised day position instead holds it for whole spans of frames.
    ///
    /// One second of 60 fps frames on a four-hour day covers two or three
    /// sampling cells, so the lighting takes at most three distinct values —
    /// against 60 (one per frame) when the position advances continuously.
    #[test]
    fn surface_lighting_settles_between_day_cycle_steps() {
        let settings = moving_day_cycle();
        // Dawn: the fastest-changing part of the cycle, and so the worst case.
        let start = f64::from(settings.day_length) * 0.25;
        let mut distinct = Vec::new();
        for frame in 0..60 {
            let lighting = lighting_at(&settings, start + f64::from(frame) / 60.0);
            if distinct.last() != Some(&lighting) {
                distinct.push(lighting);
            }
        }
        assert!(
            distinct.len() <= 3,
            "one second of frames resolved {} distinct surface lightings",
            distinct.len()
        );
        assert!(
            distinct.iter().all(Option::is_some),
            "the preset day cycle should resolve a sky frame at every sample"
        );
    }

    /// …and the lighting still *tracks* the day: the sun that settles between
    /// steps has plainly moved a few minutes later.
    #[test]
    fn surface_lighting_still_follows_the_day_cycle() {
        let settings = moving_day_cycle();
        let start = f64::from(settings.day_length) * 0.25;
        assert_ne!(
            lighting_at(&settings, start),
            lighting_at(&settings, start + 300.0),
            "five minutes of a four-hour day should relight the ground"
        );
    }

    /// Whether every component of `actual` is within `1e-3` of `expected`.
    fn close(actual: Vec3, expected: Vec3) -> bool {
        (actual.x - expected.x).abs() < 1e-3
            && (actual.y - expected.y).abs() < 1e-3
            && (actual.z - expected.z).abs() < 1e-3
    }

    /// The legacy preset cycle at day position 0.35 — the sky of the
    /// `viewer-sunlit-face-clips-two-channels` cross-check — resolves to the
    /// `sunlit` and `amblit` worked by hand from the reference's own formulas and
    /// the uniforms both viewers' scene dumps reported for that frame (sunlight
    /// normalised to `(0.9628, 0.9734, 1.0)`, ambient `(0.906, 0.6977, 0.798)`,
    /// cloud shadow 0.27, sun elevation sine 0.6325).
    ///
    /// Those numbers are not arbitrary: fed through `softenLight`'s classic
    /// combine they predict the reference's sunless side of the plywood box at
    /// sRGB `(92, 61, 48)`, and the reference drew it at `(88, 59, 46)`.
    #[test]
    fn surface_lighting_matches_the_reference_at_a_classic_morning() {
        let settings = moving_day_cycle();
        let sky = settings
            .blended_sky_settings(0.0, 0.35)
            .expect("the preset cycle resolves a sky at every position");
        let lighting = resolve_sky(&sky).surface_lighting;
        assert_eq!(lighting.mode, SkyLightingMode::Classic);
        assert!(
            close(lighting.sunlit, Vec3::new(0.7602, 0.6479, 0.5107)),
            "sunlit {:?}",
            lighting.sunlit
        );
        assert!(
            close(lighting.amblit, Vec3::new(0.5281, 0.4339, 0.4796)),
            "amblit {:?}",
            lighting.amblit
        );
    }

    /// A sky that authors a reflection-probe ambiance is an EEP sky, lit in linear
    /// light with the probes' ambient, and carries its ambiance to the shader.
    #[test]
    fn a_sky_with_probe_ambiance_lights_surfaces_as_eep() {
        let mut sky = sky_settings_from(&MIDDAY);
        sky.reflection_probe_ambiance = 0.4;
        let lighting = resolve_sky(&sky).surface_lighting;
        assert_eq!(lighting.mode, SkyLightingMode::Eep);
        assert_eq!(lighting.probe_ambiance.to_bits(), 0.4_f32.to_bits());
    }

    /// A **legacy** sky's sunlight reaches the sky shader normalised to a maximum
    /// component of 1.0, because the reference's hardware-light sync overwrites
    /// the uniform in classic mode (`shader_light_colors`). Linden's `A-6PM`
    /// authors 2.8386 and `A-6AM` 2.37, and rendering either at its authored
    /// brightness is what made our sunset three times too bright.
    #[test]
    fn a_legacy_sky_over_one_reaches_the_shader_normalised() {
        for preset in [&SUNSET, &SUNRISE] {
            let sky = sky_settings_from(preset);
            let (sunlight, moonlight) = shader_light_colors(&sky);
            assert_eq!(sunlight, Vec3::ONE, "{} sunlight", preset.label);
            assert_eq!(moonlight, Vec3::ONE, "{} moonlight", preset.label);
        }
    }

    /// A legacy sky whose sunlight is already inside the ceiling passes through
    /// untouched — which is why midday and midnight matched the reference all
    /// along, and why the divergence looked like a sunset-only bug.
    #[test]
    fn a_legacy_sky_under_one_passes_through() {
        for preset in [&MIDDAY, &MIDNIGHT] {
            let sky = sky_settings_from(preset);
            let (sunlight, _moonlight) = shader_light_colors(&sky);
            let raw = Vec3::from_array(super::color_alpha_rgb(sky.sunlight_color));
            assert_eq!(sunlight, raw, "{} sunlight", preset.label);
        }
    }

    /// An **EEP** sky (one that authors a reflection-probe ambiance) is not in
    /// classic mode, so nothing overwrites its uniforms and its authored
    /// brightness reaches the shader whole, over 1.0 included.
    #[test]
    fn an_eep_sky_keeps_its_authored_sunlight() {
        let mut sky = sky_settings_from(&SUNSET);
        sky.reflection_probe_ambiance = 0.5;
        let (sunlight, _moonlight) = shader_light_colors(&sky);
        let raw = Vec3::from_array(super::color_alpha_rgb(sky.sunlight_color));
        assert_eq!(sunlight, raw);
    }

    /// With neither body above the horizon the reference gives light 0 no colour
    /// at all ("prevent underlighting from having neither lightsource facing
    /// us"), rather than the frame's.
    #[test]
    fn a_sky_with_no_body_up_is_unlit() {
        let mut sky = sky_settings_from(&MIDDAY);
        // Both bodies driven below the horizon: the sun straight down, and the
        // moon with it rather than diametrically opposed to it.
        let down = || azimuth_altitude_to_rotation(0.0, -core::f32::consts::FRAC_PI_2);
        sky.sun_rotation = down();
        sky.moon_rotation = down();
        assert_eq!(shader_light_colors(&sky), (Vec3::ZERO, Vec3::ZERO));
    }

    /// The atmospheric `sunlit` a surface is lit by reddens as the sun drops: it is
    /// the body's colour attenuated by "roughly cosecant(sun elevation)" slabs of
    /// air, and blue is attenuated hardest because `blue_density` is largest there.
    ///
    /// This is why the reference's specular streak on the water is *orange* and ours
    /// was white — the highlight is scaled by this, and it was not being computed at
    /// all.
    #[test]
    fn the_atmospheric_sunlit_reddens_as_the_sun_drops() {
        let sky = sky_settings_from(&MIDDAY);

        let at = |altitude: f32| {
            let mut sky = sky.clone();
            sky.sun_rotation = azimuth_altitude_to_rotation(0.0, altitude);
            super::resolve_sky(&sky).sunlit
        };
        let high = at(core::f32::consts::FRAC_PI_2);
        let low = at(0.05);

        // A ratio, not a magnitude: what "warm" means is that blue has fallen
        // further than red, whatever the two absolute levels are.
        let high_ratio = high.z / high.x;
        let low_ratio = low.z / low.x;
        assert!(
            low_ratio < high_ratio,
            "a low sun must be warmer than a high one: blue/red {low_ratio} at the \
             horizon against {high_ratio} overhead",
        );
        // And dimmer: the same air that reddens it also absorbs it.
        assert!(
            low.length() < high.length(),
            "a low sun must be dimmer: {low:?} against {high:?}",
        );
    }

    /// The haze attenuation coefficient is per-metre and positive, so a shader that
    /// exponentiates it against a distance dims with range rather than brightening
    /// — and it is small enough that the sea a few hundred metres out is dimmed by a
    /// few percent, not extinguished.
    #[test]
    fn the_haze_attenuation_coefficient_dims_with_distance() {
        let resolved = super::resolve_sky(&sky_settings_from(&MIDDAY));
        let coefficient = resolved.haze_atten_coef;
        assert!(
            coefficient.min_element() > 0.0,
            "expected a positive per-metre coefficient, got {coefficient:?}",
        );
        // 256 m — one region — should still leave most of the light.
        let atten = (-coefficient * 256.0).exp();
        assert!(
            atten.min_element() > 0.5 && atten.max_element() < 1.0,
            "over one region the haze should dim, not extinguish: {atten:?}",
        );
    }

    /// A sun or moon disc is drawn only above the horizon *and* only when the
    /// frame names a texture. A nil id is "no disc", as in the reference, and not
    /// the built-in disc: OpenSim's default sky names no sun texture, and drew a
    /// disc here that Firestorm does not.
    #[test]
    fn a_disc_needs_its_body_up_and_a_texture() {
        let texture = Some(TextureKey::from(sl_client_bevy::DEFAULT_MOON_TEXTURE));
        assert!(disc_drawn(true, texture));
        assert!(!disc_drawn(true, None));
        assert!(!disc_drawn(false, texture));
        assert!(!disc_drawn(false, None));
    }

    /// The cloud dome's **mesh centre** — the one point Bevy's [`Transparent3d`]
    /// distance sort looks at — sits essentially *at* the camera the dome is
    /// anchored to, because the reference's `getCamHeight` offset is baked into the
    /// vertices and the visible cap is only the `[0, π/8]` crown of a 15 km sphere.
    ///
    /// That is why the dome cannot be ordered by distance at all: a sort distance of
    /// ~0 makes it the *nearest* transparent object in the scene and it is drawn
    /// last, over every world-anchored overlay in front of it (the name-tag bug,
    /// `viewer-nametags-occluded-by-clouds`). The fix is the
    /// [`SkyBackdrop`](crate::transparency::SkyBackdrop) bucket, and this test pins
    /// the premise: if the dome geometry ever moved its centre out into the sky, the
    /// bucket would stop being load-bearing and this test should be revisited rather
    /// than silently drifting.
    #[test]
    fn the_cloud_dome_mesh_is_centred_on_the_camera() {
        let aabb = bevy::camera::primitives::MeshAabb::get_aabb(&build_cloud_dome_mesh())
            .expect("the cloud dome mesh has vertex positions");
        let centre = Vec3::from(aabb.center).length();
        assert!(
            centre < CLOUD_DOME_RADIUS / 100.0,
            "the cloud dome's mesh centre is {centre} m from the camera, \
             more than 1% of its {CLOUD_DOME_RADIUS} m radius",
        );
    }

    /// The cloud texture is laid on the sky the way the reference lays it: its `u`
    /// runs against **east** and its `v` against **north**. The reference bakes
    /// `((-z0 + 1) / 2, (-x0 + 1) / 2)` in a dome frame whose `z` is east and `x`
    /// north, so a vertex due east of the zenith has the smallest `u` and one due
    /// north the smallest `v` — and the layer's west-east scroll then carries the
    /// clouds west-east. Reading the axes from Bevy's `(east, up, south)` instead
    /// turned the whole layer a quarter-turn.
    #[test]
    fn the_cloud_texture_axes_follow_east_and_north() {
        let mesh = build_cloud_dome_mesh();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(VertexAttributeValues::as_float3)
            .expect("the cloud dome mesh has float positions");
        let uvs = mesh
            .attribute(Mesh::ATTRIBUTE_UV_0)
            .and_then(|values| match values {
                VertexAttributeValues::Float32x2(uvs) => Some(uvs),
                _other => None,
            })
            .expect("the cloud dome mesh has float texcoords");
        assert_eq!(positions.len(), uvs.len());
        for (&[bevy_x, _, bevy_z], &[u, v]) in positions.iter().zip(uvs) {
            // Bevy is (east, up, south).
            let east = bevy_x / CLOUD_DOME_RADIUS;
            let north = -bevy_z / CLOUD_DOME_RADIUS;
            assert!(
                (u - (1.0 - east) / 2.0).abs() < 1e-4 && (v - (1.0 - north) / 2.0).abs() < 1e-4,
                "the vertex {east} east, {north} north carries the texcoord ({u}, {v})"
            );
        }
    }

    /// The clouds fade out at the horizon across the one ring of triangles whose
    /// rows straddle the camera — `clouds.wesl` interpolates the reference's
    /// per-vertex altitude fade across it — so that ring has to be thin, or
    /// clouds smear a visible distance down onto the water. At the reference's
    /// `WLSkyDetail` it spans about half a degree of elevation.
    #[test]
    fn the_horizon_fade_band_is_under_a_degree() {
        let mesh = build_cloud_dome_mesh();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(VertexAttributeValues::as_float3)
            .expect("the cloud dome mesh has float positions");
        // One vertex per stack: the first slice of every row (theta = 0).
        let stride = CLOUD_DOME_SLICES + 1;
        let rows: Vec<&[f32; 3]> = positions.iter().step_by(stride).collect();
        // `clouds.wesl`'s cut: a vertex fades to zero once `y + 50` is negative.
        let band = rows
            .windows(2)
            .find_map(|pair| match pair {
                [above, below] if above[1] + 50.0 >= 0.0 && below[1] + 50.0 < 0.0 => {
                    Some((**above, **below))
                }
                _ => None,
            })
            .expect("one ring of the dome straddles the fade cut");
        let elevation = |p: [f32; 3]| p[1].atan2(p[0].hypot(p[2])).to_degrees();
        let span = elevation(band.0) - elevation(band.1);
        assert!(
            span > 0.0 && span < 1.0,
            "the horizon fade band spans {span}° of elevation"
        );
    }

    /// A Second Life day, in seconds (the grid default, and the length the
    /// day-position tests reason in).
    const SL_DAY_SECS: i32 = 14400;

    /// One day-cycle sampling step of an [`SL_DAY_SECS`] day, in seconds. Exact
    /// in binary (both operands are powers of two times a whole number), so a
    /// time built from it lands exactly on a cell boundary.
    fn step_secs() -> f64 {
        f64::from(SL_DAY_SECS) / DAY_POSITION_STEPS
    }

    /// Every sample taken inside one grid cell returns the **same** position, so
    /// the sky frame blended from it — and every colour and scalar derived from
    /// that frame — is bit-identical across those frames and the write-on-change
    /// guards downstream hold.
    #[test]
    fn day_position_is_stable_within_a_step() {
        let step = step_secs();
        // A whole number of steps since the epoch, i.e. exactly a cell boundary.
        let start = 3_000_000.0 * step;
        let first = quantised_day_position(start, SL_DAY_SECS, 0);
        for fraction in [0.0, 0.1, 0.25, 0.5, 0.75, 0.99] {
            // Bit patterns: the claim is that the sampled position is *identical*,
            // which is what the float-equality guards downstream test (and what
            // `float_cmp` forbids asserting with `==`).
            assert_eq!(
                quantised_day_position(start + fraction * step, SL_DAY_SECS, 0).to_bits(),
                first.to_bits(),
                "a sample {fraction} of the way through a cell left it"
            );
        }
    }

    /// The position still advances: the next cell is a different position, and a
    /// step is exactly one part in [`DAY_POSITION_STEPS`] of the day.
    #[test]
    fn day_position_advances_one_step_per_cell() {
        let step = step_secs();
        let start = 3_000_000.0 * step;
        let first = quantised_day_position(start, SL_DAY_SECS, 0);
        let next = quantised_day_position(start + step, SL_DAY_SECS, 0);
        assert_ne!(
            first.to_bits(),
            next.to_bits(),
            "the day cycle must not freeze"
        );
        #[expect(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "the grid step is a power of two, exact in f32"
        )]
        let expected = (1.0 / DAY_POSITION_STEPS) as f32;
        assert!(
            (next - first - expected).abs() < f32::EPSILON,
            "one cell should advance the position by exactly one step, got {}",
            next - first
        );
    }

    /// A region running a *short* day gets proportionally more frequent samples
    /// out of the same grid — the step is a fraction of the day, not a fixed
    /// number of seconds, because what must stay imperceptible is how far the sun
    /// moves per step.
    #[test]
    fn day_position_step_scales_with_the_day_length() {
        // A five-minute day: 48x shorter than Second Life's, so its cells are
        // 48x shorter in wall-clock seconds.
        let short_day = 300;
        let step = f64::from(short_day) / DAY_POSITION_STEPS;
        let start = 3_000_000.0 * step;
        assert_eq!(
            quantised_day_position(start + 0.5 * step, short_day, 0).to_bits(),
            quantised_day_position(start, short_day, 0).to_bits(),
        );
        assert_ne!(
            quantised_day_position(start + step, short_day, 0).to_bits(),
            quantised_day_position(start, short_day, 0).to_bits(),
        );
    }

    /// The day-cycle grid is finer than the angular grid the shadow-caster
    /// direction is already snapped to, so quantising the day position adds no
    /// sun motion coarser than the renderer already quantises away.
    #[test]
    fn a_day_step_turns_the_sun_less_than_a_shadow_snap_step() {
        let day_step_deg = 360.0 / DAY_POSITION_STEPS;
        let shadow_step_deg = (1.0 / f64::from(SHADOW_MAP_SIZE)).to_degrees();
        assert!(
            day_step_deg < shadow_step_deg,
            "a day step turns the sun {day_step_deg}°, coarser than the \
             {shadow_step_deg}° shadow-direction snap"
        );
    }

    /// The day offset phase-shifts the position, and the position wraps at the
    /// end of the day rather than running past 1.0.
    #[test]
    fn day_position_wraps_and_honours_the_offset() {
        let quarter = SL_DAY_SECS / 4;
        let midnight = 0.0;
        assert_eq!(
            quantised_day_position(midnight, SL_DAY_SECS, 0).to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(
            quantised_day_position(midnight, SL_DAY_SECS, quarter).to_bits(),
            0.25_f32.to_bits(),
            "a quarter-day offset should start the day a quarter in"
        );
        let position = quantised_day_position(f64::from(SL_DAY_SECS) * 3.5, SL_DAY_SECS, 0);
        assert!(
            (position - 0.5).abs() < f32::EPSILON,
            "three and a half days in is midday, got {position}"
        );
    }

    /// The snapped direction stays a unit vector (a valid light orientation).
    #[test]
    fn snapped_direction_is_unit_length() {
        for dir in [
            Vec3::new(0.1736, 0.9848, 0.0),
            Vec3::new(-0.452, 0.892, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.577, 0.577, 0.577),
        ] {
            let snapped = snap_shadow_direction(dir.normalize());
            assert!(
                (snapped.length() - 1.0).abs() < 1.0e-5,
                "snapped {snapped:?} should be unit length"
            );
        }
    }

    /// Two directions closer than the snap step round to the **same** snapped
    /// direction, so the shadow-caster orientation is bit-stable across the frames
    /// whose true direction drifts within one cell (the R20 shimmer fix).
    #[test]
    fn nearby_directions_snap_together() {
        let step = 1.0 / SHADOW_MAP_SIZE;
        let base = Vec3::new(-0.452, 0.892, 0.0).normalize();
        // A drift a tenth of a step should never cross a cell boundary from the
        // cell centre, so it snaps identically.
        let centre = Vec3::new(
            (base.x / step).round() * step,
            (base.y / step).round() * step,
            (base.z / step).round() * step,
        )
        .normalize();
        let nudged = (centre + Vec3::splat(0.1 * step)).normalize();
        assert_eq!(snap_shadow_direction(centre), snap_shadow_direction(nudged));
    }

    /// The snapped direction never departs the input by more than about one grid
    /// step per component, so the shadow moves at most ~one texel per step.
    #[test]
    fn snap_stays_close_to_input() {
        let step = 1.0 / SHADOW_MAP_SIZE;
        let dir = Vec3::new(0.2, 0.95, -0.24).normalize();
        let snapped = snap_shadow_direction(dir);
        // Bounded by the rounding (half a step per component) plus the small
        // re-normalisation drift.
        assert!(
            (snapped - dir).length() < 2.0 * step,
            "snapped {snapped:?} drifted too far from {dir:?}"
        );
    }

    /// A daylight sky's total ambient — a warm off-white, the shape
    /// `resolve_sky` hands `drive_sky`.
    const DAYLIGHT_AMBIENT: [f32; 3] = [0.32, 0.30, 0.25];

    /// The probe scale is the share of the sky's *own* ambient that survives:
    /// `0.0` drops the flat fill entirely (the probe is then the single ambient
    /// source), `1.0` keeps all of it, and a half keeps exactly half.
    #[test]
    fn ambient_brightness_is_the_probes_share_of_the_sky_value() {
        let (_, full) = sky_ambient_light(DAYLIGHT_AMBIENT, 1.0);
        let (_, half) = sky_ambient_light(DAYLIGHT_AMBIENT, 0.5);
        let (_, none) = sky_ambient_light(DAYLIGHT_AMBIENT, 0.0);
        assert!(full > 0.0, "a lit sky should ask for some ambient");
        assert!(
            (half - 0.5 * full).abs() < f32::EPSILON * AMBIENT_BRIGHTNESS_SCALE,
            "half the share should be half the brightness, got {half} of {full}"
        );
        assert_eq!(none.to_bits(), 0.0_f32.to_bits());
    }

    /// The regression: the share is a factor of the value the frame asks for, so
    /// a frame's ambient is the **same** however many frames have gone before it.
    ///
    /// The multiplicative `PostUpdate` post-pass this replaced computed
    /// `brightness * scale` against the resource, so a steady sky decayed as
    /// `scale^frames` — 120 frames at `0.5` is a factor of `1e-37`, i.e. black —
    /// and, because the product never equalled what the sky asked for,
    /// `drive_sky`'s write-on-change guard missed on every frame as well. Both
    /// are asserted against here: bit-identical, and never the decayed value.
    #[test]
    fn ambient_brightness_does_not_decay_across_frames() {
        let scale = 0.5;
        let (_, first) = sky_ambient_light(DAYLIGHT_AMBIENT, scale);
        let mut decaying = first;
        for frame in 1..120_u32 {
            let (_, this) = sky_ambient_light(DAYLIGHT_AMBIENT, scale);
            // Bit patterns: what `drive_sky`'s guard compares, so this is the
            // guard holding, not merely the value being close.
            assert_eq!(
                this.to_bits(),
                first.to_bits(),
                "frame {frame} asked for a different ambient than frame 0"
            );
            decaying *= scale;
        }
        assert!(
            decaying < first * 1.0e-30,
            "the post-pass this replaced should have collapsed, got {decaying}"
        );
    }

    /// The share scales the fill strength only; the tint is the sky's normalised
    /// hue and is the same whatever the probe supplies — including at `0.0`,
    /// where the colour still has to be a valid one rather than whatever a
    /// zero-brightness light happens to hold.
    #[test]
    fn ambient_tint_is_independent_of_the_probes_share() {
        let (full, _) = sky_ambient_light(DAYLIGHT_AMBIENT, 1.0);
        for scale in [0.0, 0.25, 0.5] {
            let (tinted, _) = sky_ambient_light(DAYLIGHT_AMBIENT, scale);
            assert_eq!(tinted, full, "a share of {scale} changed the ambient hue");
        }
    }

    /// A black sky (a fully overcast midnight authors one) divides by its own
    /// peak, so the tint is guarded against a zero denominator rather than
    /// reaching `GlobalAmbientLight` as a NaN colour.
    #[test]
    fn a_black_ambient_stays_finite() {
        let (color, brightness) = sky_ambient_light([0.0, 0.0, 0.0], 1.0);
        assert_eq!(brightness.to_bits(), 0.0_f32.to_bits());
        let linear = color.to_linear();
        assert!(
            linear.red.is_finite() && linear.green.is_finite() && linear.blue.is_finite(),
            "a black sky produced a non-finite ambient tint: {color:?}"
        );
    }

    /// A cloud layer drifting east at 0.1 offset units a second, anchored at
    /// zero ten seconds in.
    fn drifting() -> super::ScrollAnchor {
        super::ScrollAnchor {
            rate: bevy::math::Vec2::new(0.1, 0.0),
            base: bevy::math::Vec2::ZERO,
            at: 10.0,
        }
    }

    /// Pausing stops the clouds where they have drifted to, a pause holds
    /// them there whatever the sky does, and resuming goes on from there:
    /// nothing jumps either way.
    #[test]
    fn paused_clouds_hold_where_they_are_and_go_on_from_there() {
        use bevy::math::Vec2;

        use super::{ScrollAnchor, reanchor_scroll};

        let sky_rate = Vec2::new(0.1, 0.0);
        let paused = reanchor_scroll(drifting(), sky_rate, true, 30.0)
            .expect("a pause re-anchors the drifting layer");
        assert_eq!(
            paused,
            ScrollAnchor {
                rate: Vec2::ZERO,
                base: Vec2::new(2.0, 0.0),
                at: 30.0,
            },
            "stopped where twenty seconds of drift took it"
        );
        assert_eq!(
            reanchor_scroll(paused, sky_rate, true, 5000.0),
            None,
            "a still layer is never overdue"
        );
        assert_eq!(
            reanchor_scroll(paused, Vec2::ZERO, true, 40.0),
            None,
            "a sky that stops its clouds does not reset them while paused"
        );
        assert_eq!(
            reanchor_scroll(paused, Vec2::new(0.0, 0.3), true, 40.0),
            None,
            "nor does a new rate move them"
        );
        let resumed = reanchor_scroll(paused, sky_rate, false, 60.0)
            .expect("resuming re-anchors at the sky's rate");
        assert_eq!(
            resumed,
            ScrollAnchor {
                rate: sky_rate,
                base: Vec2::new(2.0, 0.0),
                at: 60.0,
            },
            "the clouds go on from where they stopped"
        );
    }

    /// Unpaused, the anchor behaves as before: unchanged while the rate holds
    /// and the anchor is fresh, folded on a new rate, renewed when overdue,
    /// and reset to zero by a sky that stops its clouds.
    #[test]
    fn drifting_clouds_reanchor_as_the_reference_accumulates() {
        use bevy::math::Vec2;

        use super::{CLOUD_SCROLL_REANCHOR_SECS, reanchor_scroll};

        let sky_rate = Vec2::new(0.1, 0.0);
        assert_eq!(reanchor_scroll(drifting(), sky_rate, false, 20.0), None);
        let faster = reanchor_scroll(drifting(), Vec2::new(0.2, 0.0), false, 20.0)
            .expect("a new rate re-anchors");
        assert_eq!(faster.base, Vec2::new(1.0, 0.0), "ten seconds folded in");
        assert_eq!(faster.rate, Vec2::new(0.2, 0.0));
        let late = 10.0 + CLOUD_SCROLL_REANCHOR_SECS + 1.0;
        let renewed = reanchor_scroll(drifting(), sky_rate, false, late)
            .expect("an overdue anchor is renewed");
        assert_eq!(renewed.rate, sky_rate);
        assert!(
            renewed.base.x > 180.0,
            "the drift so far is kept: {renewed:?}"
        );
        let stopped =
            reanchor_scroll(drifting(), Vec2::ZERO, false, 20.0).expect("a stop re-anchors");
        assert_eq!(
            stopped.base,
            Vec2::ZERO,
            "a sky that stops its clouds resets them"
        );
    }
}
