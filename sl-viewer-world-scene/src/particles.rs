//! Particle systems (Phase 30): fold a prim's `LLPartSysData` particle-system
//! block into the scene mirror.
//!
//! **Ingest (P30.1).** Each in-world prim may carry a particle-system block
//! (`PSBlock` / `LLPartSysData`, set by `llParticleSystem`) marking it as a
//! particle *source* — an emitter of textured billboard particles. sl-proto
//! already decodes that block into a [`ParticleSystem`] on `Object::particles`
//! (both the legacy 86-byte and the modern glow/blend-extended wire forms);
//! `particles_from_object` lifts a *live* system onto an
//! [`ObjectParticleSystem`] component that `apply_object` attaches to (or
//! clears from) each object entity as its updates arrive — ready for the P30.2
//! CPU simulation + camera-facing billboard render.
//!
//! A system whose CRC is zero is the reference viewer's "null" particle system
//! (`LLPartSysData::isNullPS`) — the sentinel `llParticleSystem([])` sends to
//! *stop* emitting — so it clears the component rather than attaching a dead
//! emitter, mirroring `LLViewerPartSourceScript::unpackPSS` returning `NULL`
//! (which makes `unpackParticleSource` mark the old source dead).
//!
//! The component is attached to the **object entity** (which carries the prim's
//! world position / rotation), so P30.2's emitter rides the prim's transform the
//! way the reference viewer's `LLViewerPartSourceScript` tracks its source
//! object.
//!
//! `apply_object`: sl_viewer_world_objects::objects
//!
//! Reference (read-only): Firestorm `LLViewerObject::unpackParticleSource` /
//! `LLViewerPartSourceScript::unpackPSS` (`indra/newview/llviewerpartsource.cpp`),
//! `LLPartSysData` (`indra/llmessage/llpartdata.cpp`).
//!
//! **Simulate + render (P30.2).** `drive_particles` runs a CPU particle
//! simulation for every [`ObjectParticleSystem`] source each frame and renders
//! its live particles as camera-facing textured billboards. It is a port of the
//! reference viewer's split of the work:
//!
//! - `Emitter::emit` ports `LLViewerPartSourceScript::update` — the burst timing
//!   accumulator (emit `burst_part_count` particles every `burst_rate` seconds),
//!   the source's angular-velocity rotation accumulation, its `max_age` death, and
//!   the four emission patterns (`DROP` / `EXPLODE` / `ANGLE` / `ANGLE_CONE`).
//! - `Particle::integrate` ports `LLViewerPartGroup::updateParticles` — the
//!   velocity/acceleration Verlet step, `TARGET_POS` / `TARGET_LINEAR` attraction,
//!   `BOUNCE`, `FOLLOW_SRC` drift, the per-particle colour / scale / glow
//!   interpolation, and the age-out kill.
//! - `build_cloud_instances` turns the live particles into a compact per-particle
//!   [`ParticleInstance`] buffer; the camera-facing billboard expansion
//!   (`LLVOPartGroup::getGeometry`, with the `FOLLOW_VELOCITY` re-orientation) and
//!   the texturing / lighting move onto the GPU in
//!   [`particle_render`](sl_viewer_kit::particle_render) — one shared unit-quad mesh, drawn
//!   instanced. The source's sprite is resolved once through the shared texture
//!   pipeline (or a procedural soft sprite when the source names no texture,
//!   mirroring `sDefaultParticleImagep`).
//!
//! The simulation runs in **Bevy world space** (Y-up): a source's position and
//! orientation come from its object entity's `GlobalTransform`, so the emitter
//! tracks the prim as it moves. Emission directions are built in Second Life space
//! (where the wire angles / axes are defined) and carried into Bevy by the single
//! [basis change](sl_viewer_kit::coords). Each source's live particles are baked into one
//! [`Mesh`] hung off a dedicated **world-space cloud entity** (not a child of the
//! source, mirroring `LLVOPartGroup` being its own spatial object), so the
//! billboards are placed by their absolute baked vertex positions.
//!
//! Deliberate simplifications from the reference (documented so they are not
//! mistaken for bugs): region **wind** is not ingested, so the `WIND` flag is a
//! no-op (particles keep their own velocity); the camera-distance / particle-size
//! **emission rate throttling** (an LOD optimisation) is not ported, only the hard
//! global particle cap; and the `RIBBON` / `BEAM` connected-strip particle kinds
//! render as ordinary billboards. A `TARGET_*` source whose target object is not
//! resolved falls back to its own position (the reference's own fallback).
//!
//! **HUD particles (P35.4).** A particle source on a **HUD attachment** (P35.1)
//! draws snow / rain / sparkles / a damage flash across the *screen*, not into the
//! world. The reference viewer models it as a second particle partition end to end
//! (`LL_PART_HUD` → `LLVOHUDPartGroup`, partition `PARTITION_HUD_PARTICLE`, render
//! type `RENDER_TYPE_HUD_PARTICLES`, billboarded against the HUD view point rather
//! than the eye, drawn unlit, and gated behind `RenderHUDParticles`).
//!
//! Here the HUD subtree already lives in a fixed patch of Bevy world space at the
//! origin (the `HudScreen` carries the basis change and
//! never moves), rendered *only* by the orthographic
//! `HudCamera` on `HUD_RENDER_LAYER`. So a HUD source's
//! `GlobalTransform` is already in that space and its particles integrate in world
//! space like any other source — the whole HUD/world split reduces to two render
//! decisions: put the cloud entity on `HUD_RENDER_LAYER` (so the HUD camera draws
//! it and the fly camera does not — the exact bug P35.1 fixed for HUD *geometry*,
//! one pipeline over), billboard its quads at the fixed HUD camera instead of the
//! fly camera, and draw it unlit (no light is on the HUD layer, so a lit HUD
//! material renders black). Mirroring the reference's `RenderHUDParticles` flag,
//! `SL_VIEWER_DISABLE_HUD_PARTICLES` suppresses HUD emitters entirely (defaulted
//! **on** for us — we have no settings UI and the point is to see it work).

use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use crate::render_overrides::RenderOverrides;
use bevy::render::batching::NoAutomaticBatching;
use sl_client_bevy::{
    ParticleSystem, TextureKey, TextureUpload, particle_pattern, upload_decoded, upload_pixels,
};

use sl_viewer_kit::coords::sl_to_bevy_rotation;
use sl_viewer_kit::particle_render::{
    ParticleBlend, ParticleDrawParams, ParticleInstance, ParticleInstances, ParticleQuad,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::{
    AVATAR_BOOST_PRIORITY, DecodedTextures, HUD_RENDER_LAYER, ObjectParticleSystem, ViewerCamera,
    WorldPhase, on_hud_layer,
};
use sl_viewer_world_objects::textures::TextureManager;

/// The particle system's own scheduling (P30.2).
///
/// `drive_particles` rebuilds each source's camera-facing billboard mesh, so
/// it orders against [`WorldPhase::CameraPositioned`] rather than naming the
/// camera system. The `SL_VIEWER_PARTICLE_FOCUS` debug aim is registered here
/// too — its ordering is this module's business, not the viewer's.
#[derive(Debug, Default)]
pub struct ParticlesPlugin;

impl Plugin for ParticlesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderOverrides>();
        app.add_systems(Startup, setup_particles).add_systems(
            Update,
            (
                drive_particles.after(WorldPhase::CameraPositioned),
                // After the driver, so a source that stopped simulating this frame
                // has its render entity reaped in the same frame (Bevy's
                // auto-inserted sync point flushes the driver's commands first).
                retire_orphaned_clouds.after(drive_particles),
            ),
        );
        if std::env::var_os("SL_VIEWER_PARTICLE_FOCUS").is_some() {
            // Aim the camera at the busiest particle cloud so an unattended
            // screenshot frames a real emitter.
            app.add_systems(
                Update,
                focus_camera_on_particles
                    .after(drive_particles)
                    .after(WorldPhase::CameraPositioned),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// P30.2 — CPU particle simulation + camera-facing billboard render.
// ---------------------------------------------------------------------------

/// The default global cap on live particles across every source, mirroring the
/// reference viewer's `LLViewerPartSim::sMaxParticleCount` (4096). Emission stops
/// once the cap is reached and resumes as particles age out, so a scene full of
/// emitters cannot swamp the simulation. Tunable live via [`SETTING_MAX_PARTICLES`].
const MAX_PARTICLES: usize = 4096;

/// The largest simulation step one frame may take, seconds — the reference
/// viewer's `llmin(update_timer.getElapsedTimeAndResetF32(), 0.1f)`
/// (`llviewerpartsim.cpp:721`), which clamps the step **once** for both the
/// emitter and the particle integration.
///
/// Without it, the frame after a decode or region-crossing hitch integrates every
/// particle across the whole gap in one step: the stream visibly jumps, and a
/// `BOUNCE` — which mirrors the particle's position about the source plane *after*
/// the step — throws it as far above the plane as that one step carried it below.
/// A one-second step at 5 m/s means a 3 m jump in a single frame.
const MAX_SIM_DT: f32 = 0.1;

/// This frame's simulation step: the frame delta capped at [`MAX_SIM_DT`], applied
/// once for the whole simulation the way the reference caps it once in
/// `LLViewerPartSim::updateSimulation`.
const fn sim_dt(delta: f32) -> f32 {
    // `f32::min` returns the other operand for a NaN, so a NaN delta also lands on
    // the cap rather than poisoning every particle position.
    delta.min(MAX_SIM_DT)
}

/// The persisted-settings section the particle-cap setting lives under.
const RENDER_SECTION: &[&str] = &["render"];

// The particle cap is surfaced by the preferences graphics tab and the
// quick-preferences panel, so its key lives in `sl-viewer-settings`; the
// default is declared here and `drive_particles` consumes it live.
pub use sl_viewer_settings::keys::particles::SETTING_MAX_PARTICLES;

/// Declare the persisted particle-cap setting (the quick-preferences panel binds
/// to it; `drive_particles` reads it each frame).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        RENDER_SECTION,
        SETTING_MAX_PARTICLES,
        sl_settings::SettingValue::U32(4096),
        "setting-desc-RenderMaxPartCount",
    );
}

/// The live particle cap: the [`SETTING_MAX_PARTICLES`] setting, or the built-in
/// `MAX_PARTICLES` default when the store is absent (e.g. the gallery app) or
/// the value does not fit a `usize`.
fn particle_cap(settings: Option<&ViewerSettings>) -> usize {
    settings
        .and_then(|settings| settings.store().get_u32(SETTING_MAX_PARTICLES).ok())
        .and_then(|count| usize::try_from(count).ok())
        .unwrap_or(MAX_PARTICLES)
}

/// The `LLPartData` per-particle flag masks (`indra/llmessage/llpartdata.h`),
/// mirrored here so the simulation reads the same bits the wire carries on
/// [`ParticleSystem::part_flags`].
mod part_flags {
    /// Interpolate colour from start to end over the particle's life
    /// (`LL_PART_INTERP_COLOR_MASK`).
    pub(super) const INTERP_COLOR: u32 = 0x01;
    /// Interpolate scale from start to end over the particle's life
    /// (`LL_PART_INTERP_SCALE_MASK`).
    pub(super) const INTERP_SCALE: u32 = 0x02;
    /// Bounce off the source's Z plane (`LL_PART_BOUNCE_MASK`).
    pub(super) const BOUNCE: u32 = 0x04;
    /// Follow the source position with no rotation (`LL_PART_FOLLOW_SRC_MASK`).
    pub(super) const FOLLOW_SRC: u32 = 0x10;
    // `LL_PART_FOLLOW_VELOCITY_MASK` (`0x20`) orients the billboard along the particle
    // velocity; that is a *render* decision, applied GPU-side in `particle.wesl` (which
    // reads the bit out of the per-instance `flags`), so it is not mirrored here — the
    // CPU simulation never inspects it.
    /// Interpolate the velocity toward the source's target
    /// (`LL_PART_TARGET_POS_MASK`).
    pub(super) const TARGET_POS: u32 = 0x40;
    /// Linearly interpolate the position from source to target
    /// (`LL_PART_TARGET_LINEAR_MASK`).
    pub(super) const TARGET_LINEAR: u32 = 0x80;
    /// The particle is emissive (fullbright) rather than lit
    /// (`LL_PART_EMISSIVE_MASK`).
    pub(super) const EMISSIVE: u32 = 0x100;
}

/// The source-flag bit marking a system as using the "new" (correct) cone angle
/// convention (`LLPartSysData::LL_PART_USE_NEW_ANGLE`); when clear, the legacy
/// emission applies an extra outer-angle rotation.
const LL_PART_USE_NEW_ANGLE: u32 = 0x02;

/// A small deterministic pseudo-random generator (a xorshift64* variant) standing
/// in for the reference viewer's `ll_frand`. Seeded per source so different
/// emitters diverge and the simulation is reproducible in tests (the workspace
/// bans wall-clock / OS randomness in library code paths that must stay testable).
#[derive(Debug, Clone)]
struct Rng {
    /// The generator state; kept non-zero (a zero state is a xorshift fixed point).
    state: u64,
}

impl Rng {
    /// Seed the generator, forcing a non-zero state.
    const fn new(seed: u64) -> Self {
        Self { state: seed | 1 }
    }

    /// The next raw 64-bit output.
    const fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A uniform `f32` in `[0, 1)` — the reference viewer's `ll_frand()`. Built by
    /// stuffing 23 random bits into an `f32` mantissa (yielding `[1, 2)`) and
    /// subtracting one, so no lossy integer→float cast is needed.
    fn frand(&mut self) -> f32 {
        let mantissa = u32::try_from(self.next_u64() >> 41).unwrap_or(0);
        f32::from_bits(0x3f80_0000 | mantissa) - 1.0
    }

    /// A uniform `f32` in `[0, max)` — the reference viewer's `ll_frand(max)`.
    fn frand_max(&mut self, max: f32) -> f32 {
        self.frand() * max
    }

    /// A random unit vector uniformly distributed over the sphere, matching the
    /// reference `EXPLODE` pattern's rejection-sampled direction (reject points
    /// outside the unit ball or too near the origin, then normalise).
    fn unit_vector(&mut self) -> Vec3 {
        // Bounded so a pathological RNG cannot loop forever; the reference's own
        // acceptance region covers most of the cube, so a hit is near-certain.
        for _ in 0..32 {
            let v = Vec3::new(
                self.frand_max(2.0) - 1.0,
                self.frand_max(2.0) - 1.0,
                self.frand_max(2.0) - 1.0,
            );
            let mag2 = v.length_squared();
            if (0.01..=1.0).contains(&mag2) {
                return v.normalize();
            }
        }
        Vec3::Z
    }
}

/// One live particle, its state in **Bevy world space** (Y-up). Ported from the
/// reference viewer's `LLViewerPart`.
#[derive(Debug, Clone)]
struct Particle {
    /// The world position.
    pos: Vec3,
    /// The world velocity, metres per second.
    velocity: Vec3,
    /// The constant world acceleration applied each step (`mPartAccel`).
    accel: Vec3,
    /// The seconds this particle has been alive.
    age: f32,
    /// The particle's maximum lifetime, seconds (`mMaxAge`).
    max_age: f32,
    /// The per-particle flags (`part_flags::*`).
    flags: u32,
    /// The start / end RGBA colours (wire bytes) interpolated across the life.
    start_color: [u8; 4],
    /// The end RGBA colour (wire bytes).
    end_color: [u8; 4],
    /// The start / end `(x, y)` billboard size, metres.
    start_scale: [f32; 2],
    /// The end `(x, y)` billboard size, metres.
    end_scale: [f32; 2],
    /// The current interpolated colour, normalised to `0.0..=1.0` for the vertex
    /// colour.
    color: [f32; 4],
    /// The current interpolated `(x, y)` billboard size, metres.
    scale: [f32; 2],
    /// The start / end glow (`PSYS_PART_*_GLOW`, `0.0..=1.0`), interpolated across the
    /// life like the colour.
    start_glow: f32,
    /// The end glow.
    end_glow: f32,
    /// The current interpolated glow, fed to the vertex so the cloud's glow draw can
    /// add it into the scene alpha (the glow mask).
    glow: f32,
    /// The `FOLLOW_SRC` position offset from the source, retained between steps so
    /// the particle drifts *with* the moving source (`mPosOffset`).
    pos_offset: Vec3,
}

impl Particle {
    /// Advance this particle by `dt` seconds against its source and target world
    /// positions, returning whether it is still alive (young enough). A port of
    /// `LLViewerPartGroup::updateParticles`.
    fn integrate(&mut self, dt: f32, src: Vec3, target: Vec3) -> bool {
        let cur_time = self.age + dt;
        let frac = if self.max_age > 0.0 {
            (cur_time / self.max_age).clamp(0.0, 1.0)
        } else {
            1.0
        };

        // Drift with the source before the physics step.
        if self.flags & part_flags::FOLLOW_SRC != 0 {
            self.pos = v_add(src, self.pos_offset);
        }

        // WIND is a no-op here (region wind is not ingested — see the module docs).

        // Steer the velocity toward the target (a damped approach).
        if self.flags & part_flags::TARGET_POS != 0 {
            let remaining = (self.max_age - self.age).max(1.0e-4);
            let step = (dt / remaining).clamp(0.0, 0.1) * 5.0;
            let delta = v_scale(v_sub(target, self.pos), 1.0 / remaining);
            self.velocity = v_add(v_scale(self.velocity, 1.0 - step), v_scale(delta, step));
        }

        if self.flags & part_flags::TARGET_LINEAR != 0 {
            // Ride a straight line from source to target over the particle's life.
            let delta = v_sub(target, src);
            self.pos = v_add(src, v_scale(delta, frac));
            self.velocity = delta;
        } else {
            // Ordinary velocity/acceleration integration (`x += v·dt + ½·a·dt²`).
            self.pos = v_add(
                v_add(self.pos, v_scale(self.velocity, dt)),
                v_scale(self.accel, 0.5 * dt * dt),
            );
            self.velocity = v_add(self.velocity, v_scale(self.accel, dt));
        }

        // Bounce off the source's up-plane (Bevy Y is Second Life Z / up).
        if self.flags & part_flags::BOUNCE != 0 {
            let dz = self.pos.y - src.y;
            if dz < 0.0 {
                self.pos.y += -2.0 * dz;
                self.velocity.y *= -0.75;
            }
        }

        // Re-derive the source offset after moving, so `FOLLOW_SRC` tracks a moving
        // source next step.
        if self.flags & part_flags::FOLLOW_SRC != 0 {
            self.pos_offset = v_sub(self.pos, src);
        }

        // Colour: interpolate start→end when flagged, else hold the start colour.
        self.color = if self.flags & part_flags::INTERP_COLOR != 0 {
            lerp_color(self.start_color, self.end_color, frac)
        } else {
            color_to_f32(self.start_color)
        };

        // Glow interpolates with the colour/alpha group (`INTERP_COLOR`), else holds the
        // start glow — the reference lerps glow alongside the particle colour.
        self.glow = if self.flags & part_flags::INTERP_COLOR != 0 {
            lerp(self.start_glow, self.end_glow, frac)
        } else {
            self.start_glow
        };

        // Scale: interpolate start→end when flagged, else hold the start scale.
        self.scale = if self.flags & part_flags::INTERP_SCALE != 0 {
            [
                lerp(self.start_scale[0], self.end_scale[0], frac),
                lerp(self.start_scale[1], self.end_scale[1], frac),
            ]
        } else {
            self.start_scale
        };

        self.age = cur_time;
        // The reference kills a particle once its age passes its max age.
        self.age <= self.max_age
    }
}

/// The per-source emitter runtime state, ported from the reference viewer's
/// `LLViewerPartSourceScript`: the burst-timing accumulators, the accumulated
/// angular-velocity rotation, and the source's own age (for a `max_age` death).
#[derive(Debug, Clone)]
struct Emitter {
    /// The source's total elapsed time, seconds (`mLastUpdateTime`).
    last_update_time: f32,
    /// The time of the last emitted burst, seconds (`mLastPartTime`).
    last_part_time: f32,
    /// The accumulated rotation from the source's angular velocity, in Second Life
    /// space (`mRotation`), applied to `ANGLE` / `ANGLE_CONE` emission directions.
    rotation: Quat,
    /// Whether the source has outlived its `max_age` and stopped emitting.
    dead: bool,
    /// The per-source pseudo-random generator.
    rng: Rng,
}

/// Where one emit step's particles go: this cloud's buffer, the running
/// world-wide count, and the shared cap that count is held under.
struct EmitInto<'a> {
    /// This cloud's particle buffer, appended to.
    particles: &'a mut Vec<Particle>,
    /// The running world-wide particle count.
    total: &'a mut usize,
    /// The shared cap that count is held under.
    cap: usize,
}

impl Emitter {
    /// A fresh emitter seeded from the source entity's bits.
    const fn new(seed: u64) -> Self {
        Self {
            last_update_time: 0.0,
            last_part_time: 0.0,
            rotation: Quat::IDENTITY,
            dead: false,
            rng: Rng::new(seed),
        }
    }

    /// Start the source's life over: its age and the time of its last burst go
    /// back to zero (`mLastUpdateTime` / `mLastPartTime`), and a source that had
    /// outlived its max age emits again.
    const fn start_over(&mut self) {
        self.last_update_time = 0.0;
        self.last_part_time = 0.0;
        self.dead = false;
    }

    /// Emit any particles due this frame, appending them to `particles` and
    /// bumping the shared live count `total` (never past `cap`). A port of
    /// `LLViewerPartSourceScript::update`'s burst loop.
    ///
    /// `src` is the source's world position and `q_sl` its Second Life-space world
    /// rotation (both from its object entity's `GlobalTransform`).
    fn emit(
        &mut self,
        system: &ParticleSystem,
        dt: f32,
        src: Vec3,
        q_sl: Quat,
        into: EmitInto<'_>,
    ) {
        let EmitInto {
            particles,
            total,
            cap,
        } = into;
        if self.dead {
            return;
        }
        let old_update_time = self.last_update_time;
        self.last_update_time += dt;
        let mut dt_update = self.last_update_time - self.last_part_time;

        // A source with a finite max age dies (and stops emitting) once it outlives
        // it, mirroring `setDead()`.
        if system.max_age > 0.0 && (system.start_age + self.last_update_time) > system.max_age {
            self.dead = true;
            return;
        }

        let mut first_run = old_update_time <= 0.0;
        // Clamp a long stall so a huge frame gap cannot spawn an unbounded backlog.
        let max_time = (10.0 * system.burst_rate).max(1.0);
        dt_update = dt_update.min(max_time);

        while dt_update > system.burst_rate || first_run {
            first_run = false;

            // Accumulate the source rotation by its angular velocity (Second Life
            // space), or reset it when the source is not spinning.
            let av = vector_to_vec3(&system.angular_velocity);
            let av_mag = av.length();
            if av_mag != 0.0 {
                let dquat = Quat::from_axis_angle(av.normalize(), dt * av_mag);
                self.rotation = self.rotation.mul_quat(dquat);
            } else {
                self.rotation = Quat::IDENTITY;
            }

            if *total >= cap {
                self.last_part_time = self.last_update_time;
                break;
            }

            for _ in 0..system.burst_part_count {
                if *total >= cap {
                    break;
                }
                particles.push(self.spawn_particle(system, src, q_sl));
                *total = total.saturating_add(1);
            }

            self.last_part_time = self.last_update_time;
            dt_update -= system.burst_rate;
        }
    }

    /// Build one freshly emitted particle for the source's pattern, positioned and
    /// launched per `LLViewerPartSourceScript::update`'s pattern branches.
    fn spawn_particle(&mut self, system: &ParticleSystem, src: Vec3, q_sl: Quat) -> Particle {
        let accel = sl_to_bevy_rotation().mul_vec3(vector_to_vec3(&system.acceleration));
        let (pos, velocity) = self.launch(system, src, q_sl);
        Particle {
            pos,
            velocity,
            accel,
            age: 0.0,
            max_age: system.part_max_age,
            flags: system.part_flags,
            start_color: system.part_start_color,
            end_color: system.part_end_color,
            start_scale: system.part_start_scale,
            end_scale: system.part_end_scale,
            color: color_to_f32(system.part_start_color),
            scale: system.part_start_scale,
            start_glow: system.part_start_glow,
            end_glow: system.part_end_glow,
            glow: system.part_start_glow,
            pos_offset: Vec3::ZERO,
        }
    }

    /// Compute a new particle's world position and velocity for the source's
    /// emission pattern.
    fn launch(&mut self, system: &ParticleSystem, src: Vec3, q_sl: Quat) -> (Vec3, Vec3) {
        use particle_pattern::{ANGLE, ANGLE_CONE, ANGLE_CONE_EMPTY, DROP, EXPLODE};
        if system.pattern & DROP != 0 {
            // Dropped straight from the source with no initial velocity.
            (src, Vec3::ZERO)
        } else if system.pattern & EXPLODE != 0 {
            // Blown outward in a random direction (frame-independent, so built
            // directly in Bevy space).
            let dir = self.rng.unit_vector();
            let speed = self.burst_speed(system);
            (
                v_add(src, v_scale(dir, system.burst_radius)),
                v_scale(dir, speed),
            )
        } else if system.pattern & (ANGLE | ANGLE_CONE | ANGLE_CONE_EMPTY) != 0 {
            // Emitted within a cone about the source's up axis. The direction is
            // built in Second Life space (where the wire angles are defined), then
            // carried into Bevy by the basis change.
            let dir_bevy = self.cone_direction(system, q_sl);
            let speed = self.burst_speed(system);
            (
                v_add(src, v_scale(dir_bevy, system.burst_radius)),
                v_scale(dir_bevy, speed),
            )
        } else {
            // Unknown pattern: behave like `DROP` (the reference's fall-through).
            (src, Vec3::ZERO)
        }
    }

    /// A random launch speed in `[burst_speed_min, burst_speed_max]`.
    fn burst_speed(&mut self, system: &ParticleSystem) -> f32 {
        system.burst_speed_min
            + self
                .rng
                .frand_max(system.burst_speed_max - system.burst_speed_min)
    }

    /// The unit launch direction (in Bevy space) for the `ANGLE` / `ANGLE_CONE`
    /// patterns — a port of the reference's `part_dir_vector` construction, built
    /// in Second Life space then mapped to Bevy.
    fn cone_direction(&mut self, system: &ParticleSystem, q_sl: Quat) -> Vec3 {
        use particle_pattern::{ANGLE_CONE, ANGLE_CONE_EMPTY};
        // Start pointing up the source's Second Life Z axis.
        let mut dir = Vec3::Z;
        // A random angle between the inner and outer cone half-angles, on a random
        // side of the axis.
        let mut angle =
            system.inner_angle + self.rng.frand_max(system.outer_angle - system.inner_angle);
        if self.rng.frand() < 0.5 {
            angle = -angle;
        }
        dir = Quat::from_axis_angle(Vec3::X, angle).mul_vec3(dir);
        // A full cone spins the tilted direction around the axis; a plain `ANGLE`
        // stays on the X-tilt plane.
        if system.pattern & (ANGLE_CONE | ANGLE_CONE_EMPTY) != 0 {
            let spin = self.rng.frand_max(4.0 * core::f32::consts::PI);
            dir = Quat::from_axis_angle(Vec3::Z, spin).mul_vec3(dir);
        }
        // The legacy (non-"new"-angle) convention applies an extra outer-angle tilt.
        if system.flags & LL_PART_USE_NEW_ANGLE == 0 {
            dir = Quat::from_axis_angle(Vec3::X, system.outer_angle).mul_vec3(dir);
        }
        // Apply the source's own orientation, then its accumulated spin (both in
        // Second Life space), then carry the whole direction into Bevy.
        dir = q_sl.mul_vec3(dir);
        dir = self.rotation.mul_vec3(dir);
        sl_to_bevy_rotation().mul_vec3(dir)
    }
}

/// The render + simulation state for one particle source, carried on the source
/// object entity itself.
///
/// It lives here rather than in a scene-wide map keyed by source entity because a
/// source's simulation state *is* a fact about that source: the sim is then a
/// mutable query over the sources, a source whose object despawns takes its cloud
/// state with it, and the driver needs no snapshot of the query to release its
/// borrow before mutating a resource. What the ECS does *not* do for us is retire a
/// cloud whose source stops emitting but whose object lives on, nor despawn the
/// separate *render* entity (`Cloud::entity`, deliberately not a child — its
/// particles are in absolute world coordinates); [`retire_orphaned_clouds`] reaps
/// both.
#[derive(Debug, Component)]
pub struct Cloud {
    /// The source emitter state.
    emitter: Emitter,
    /// The source's live particles.
    particles: Vec<Particle>,
    /// The world-space entity carrying this source's shared quad mesh plus the
    /// per-frame [`ParticleInstances`] / [`ParticleDrawParams`] the instanced render
    /// reads (not a child of the object entity — its particles are in absolute world
    /// coordinates).
    entity: Entity,
    /// The system this cloud's emitter was last configured for; a change resets the
    /// emitter.
    system: ParticleSystem,
    /// The sprite the cloud is drawn with ([`shown_sprite`]): the source's
    /// named texture or the one `@setcam_textures` forces, `None` for the
    /// default soft blob. A change re-resolves the texture.
    shown: Option<TextureKey>,
    /// The resolved diffuse texture handle (the source's sprite, or the default soft
    /// blob until — or unless — the named sprite decodes).
    texture: Handle<Image>,
    /// Whether the cloud's diffuse texture has been resolved yet.
    texture_applied: bool,
    /// Whether the cloud entity is currently visible (has live particles). Tracked so
    /// the `Visibility` component is only rewritten on a change, and so an empty
    /// (zero-particle) cloud is hidden — kept out of the render queue — rather than
    /// drawn with a zero-length instance buffer.
    visible: bool,
    /// Whether this source is a **HUD attachment** (P35.4): its cloud entity sits on
    /// `HUD_RENDER_LAYER` (drawn by the HUD camera, not the fly camera) and renders
    /// unlit. Tracked so a source whose HUD classification arrives a frame late (the
    /// layer propagates in `PostUpdate`) is re-layered when it flips.
    is_hud: bool,
    /// What the cloud has drawn since it was seeded, for the automation's
    /// particle probe ([`live_clouds`]).
    history: CloudHistory,
}

/// What a particle cloud has drawn since its source was seeded: the frames it
/// showed live particles in, how often it went empty again after showing some,
/// and how often a re-tuned system restarted it.
///
/// A steady stream — one whose particles outlive the gap between its bursts —
/// never empties and never restarts while its system stays the same, however
/// many object updates repeat that system. Either count climbing on such a
/// stream is the cloud flickering. The counts belong to the cloud, so a source
/// whose cloud was retired and seeded afresh starts from nothing, under a new
/// render entity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CloudHistory {
    /// The frames the cloud drew live particles in.
    pub shown_frames: u64,
    /// How often the cloud went from live particles to none.
    pub emptied: u32,
    /// How often a re-tuned particle system restarted the cloud's emitter.
    pub restarts: u32,
}

impl CloudHistory {
    /// Count one frame of the cloud: whether it drew particles the frame
    /// before (`was_shown`) and whether it draws any now (`shown`).
    const fn note_frame(&mut self, was_shown: bool, shown: bool) {
        if shown {
            self.shown_frames = self.shown_frames.saturating_add(1);
        } else if was_shown {
            self.emptied = self.emptied.saturating_add(1);
        }
    }

    /// Count a restart of the cloud's emitter by a re-tuned system.
    const fn note_restart(&mut self) {
        self.restarts = self.restarts.saturating_add(1);
    }
}

/// One particle source's cloud as the simulation holds it now, for the
/// automation's particle probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveCloud {
    /// The source object's entity.
    pub source: Entity,
    /// The cloud's render entity. A source whose cloud was retired and seeded
    /// again has a new one.
    pub render: Entity,
    /// The live particles the cloud holds this frame.
    pub live: usize,
    /// Whether the cloud is drawn this frame.
    pub shown: bool,
    /// What the cloud has drawn since it was seeded.
    pub history: CloudHistory,
}

/// Every particle source's cloud `world` simulates — the automation's particle
/// probe reads it. Empty in an app without the particle simulation.
#[must_use]
pub fn live_clouds(world: &mut World) -> Vec<LiveCloud> {
    let mut clouds = world.query::<(Entity, &Cloud)>();
    clouds
        .iter(world)
        .map(|(source, cloud)| LiveCloud {
            source,
            render: cloud.entity,
            live: cloud.particles.len(),
            shown: cloud.visible,
            history: cloud.history,
        })
        .collect()
}

/// Points a particle **render** entity back at the source object whose [`Cloud`]
/// drives it (P30.2).
///
/// The render entity is deliberately not a child of its source — its particles are
/// in absolute world coordinates, so it must not inherit the source's transform —
/// which means the ECS does not reap it when the source despawns. This back-pointer
/// is what lets [`retire_orphaned_clouds`] recognise a render entity whose source is
/// gone (or has stopped being a particle source) and despawn it.
#[derive(Debug, Component)]
pub struct CloudOf(Entity);

/// The world-space centroid of the cloud holding the most live particles, with
/// that count — the debug focus target for [`focus_camera_on_particles`]. `None`
/// when no cloud has any live particles yet.
fn busiest_centroid<'cloud>(clouds: impl Iterator<Item = &'cloud Cloud>) -> Option<(Vec3, usize)> {
    {
        let cloud = clouds
            .filter(|cloud| !cloud.particles.is_empty())
            .max_by_key(|cloud| cloud.particles.len())?;
        let count = cloud.particles.len();
        let mut sum = Vec3::ZERO;
        for part in &cloud.particles {
            sum = v_add(sum, part.pos);
        }
        // `count` is non-zero (the filter kept only non-empty clouds).
        let inv = 1.0 / f32::from(u16::try_from(count).unwrap_or(u16::MAX));
        Some((v_scale(sum, inv), count))
    }
}

/// A debug affordance (env `SL_VIEWER_PARTICLE_FOCUS`): once any source has live
/// particles, put the camera in **flycam** looking at the busiest particle cloud
/// from a few metres back, so an unattended screenshot run frames a real emitter
/// without hand-aiming. Runs after [`drive_particles`] (so this frame's particles
/// are in) and after `position_camera` (so it
/// overrides the follow pose). Flycam is the only mode whose pose a system may
/// write directly (the others recompute it), so it switches there. The plugin
/// registers it only when the variable is set, read once as the App is built.
pub(crate) fn focus_camera_on_particles(
    clouds: Query<&Cloud>,
    mut mode: ResMut<sl_viewer_world_api::CameraMode>,
    mut camera: Query<(&mut Transform, &mut sl_viewer_world_api::CameraRig), With<ViewerCamera>>,
) {
    let Some((centroid, _count)) = busiest_centroid(clouds.iter()) else {
        return;
    };
    let Ok((mut transform, mut rig)) = camera.single_mut() else {
        return;
    };
    // Stand back along +X/+Y from the cloud and look at it, in flycam so the pose
    // sticks (and the rig aim is seeded so the flycam driver reproduces it).
    *mode = sl_viewer_world_api::CameraMode::Flycam;
    let eye = v_add(centroid, Vec3::new(6.0, 3.0, 6.0));
    let look = Vec3::new(centroid.x - eye.x, centroid.y - eye.y, centroid.z - eye.z);
    rig.aim_along(look);
    *transform = Transform::from_translation(eye).looking_at(centroid, Vec3::Y);
}

/// A procedural soft round particle sprite, uploaded once at startup and used
/// whenever a source names no texture — the counterpart of the reference viewer's
/// bundled `sDefaultParticleImagep` ("pixiesmall.j2c"), which is likewise a soft
/// white blob.
#[derive(Debug, Resource)]
pub(crate) struct DefaultParticleImage(Handle<Image>);

/// Startup: build and upload the procedural default particle sprite.
pub fn setup_particles(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let handle = images.add(default_particle_image());
    commands.insert_resource(DefaultParticleImage(handle));
}

/// Build the procedural default particle sprite: a small white square whose alpha
/// falls off smoothly to zero at the edges (a round soft blob).
///
/// Sampled with a **repeating** address mode, like every other texture this
/// viewer builds. It makes no visual difference here — a billboard quad's UVs
/// span exactly `[0, 1]`, so nothing ever samples off the end — but Bevy's
/// default is clamp-to-edge, and a texture path that leaves the default in place
/// is the R22h shape waiting for a caller whose UVs *do* leave the unit square.
/// `sl_client_bevy_viewer::render_test`'s sampler check holds every path to this, and it found
/// this one.
fn default_particle_image() -> Image {
    const SIZE: u32 = 32;
    let mut data: Vec<u8> = Vec::new();
    let half = f32::from(u16::try_from(SIZE).unwrap_or(0)) * 0.5;
    for y in 0..SIZE {
        for x in 0..SIZE {
            // The pixel centre offset from the sprite centre, normalised to the
            // half-width so the falloff reaches zero at the edge.
            let fx = (f32::from(u16::try_from(x).unwrap_or(0)) + 0.5 - half) / half;
            let fy = (f32::from(u16::try_from(y).unwrap_or(0)) + 0.5 - half) / half;
            let r = (fx * fx + fy * fy).sqrt();
            // A smooth radial falloff (1 at centre, 0 at radius 1), squared for a
            // softer edge.
            let a = (1.0 - r).clamp(0.0, 1.0);
            let alpha = a * a;
            data.push(255);
            data.push(255);
            data.push(255);
            data.push(float_to_u8(alpha * 255.0));
        }
    }
    // `COLOR` so the white blob reads the same brightness as fetched sprites, and —
    // see the doc comment — repeating, like every other texture path here.
    upload_pixels(SIZE, SIZE, data, TextureUpload::WORLD_COLOR)
}

/// The colour blend function a particle system draws with: its own source and
/// destination factor. A whole system shares one blend function (it lives on the
/// system's particle *template*), so one pair per cloud drives the pipeline
/// specialization in [`particle_render`](sl_viewer_kit::particle_render).
const fn particle_blend(system: &ParticleSystem) -> ParticleBlend {
    ParticleBlend::from_wire(system.part_blend_func_source, system.part_blend_func_dest)
}

/// Whether a cloud renders unlit (fullbright): an `EMISSIVE` system, one that
/// blends additively (the glow / fire look reads wrong when lit), or a **HUD**
/// cloud (P35.4 — no light is on the HUD layer, so a lit HUD material renders
/// black, and the reference forces `LLFace::FULLBRIGHT` on every HUD face). A whole
/// system shares its particle-template flags, so the choice is system-wide.
fn is_unlit(system: &ParticleSystem, is_hud: bool) -> bool {
    is_hud || system.part_flags & part_flags::EMISSIVE != 0 || particle_blend(system).is_additive()
}

/// Convert a Second Life [`Vector`](sl_client_bevy::Vector) into a Bevy [`Vec3`]
/// with its components carried across verbatim (no basis change) — for a vector
/// that is *rotated* into Bevy space separately, such as an emission direction
/// built in Second Life space.
const fn vector_to_vec3(vector: &sl_client_bevy::Vector) -> Vec3 {
    Vec3::new(vector.x, vector.y, vector.z)
}

/// Component-wise `a + b`. The workspace `arithmetic_side_effects` lint fires on
/// the glam `+` operator (not on the plain `f32` arithmetic inside), so the
/// particle math routes vector sums through these helpers.
fn v_add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// Component-wise `a - b` (see [`v_add`] for why this is a helper).
fn v_sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// Component-wise `v * s` (see [`v_add`] for why this is a helper).
fn v_scale(v: Vec3, s: f32) -> Vec3 {
    Vec3::new(v.x * s, v.y * s, v.z * s)
}

/// Linear interpolation between two `f32`s.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Convert a wire RGBA colour (bytes) to a normalised `0.0..=1.0` `[f32; 4]`.
fn color_to_f32(color: [u8; 4]) -> [f32; 4] {
    [
        f32::from(color[0]) / 255.0,
        f32::from(color[1]) / 255.0,
        f32::from(color[2]) / 255.0,
        f32::from(color[3]) / 255.0,
    ]
}

/// Interpolate two wire RGBA colours by `t`, returning the normalised result — the
/// reference's full-RGBA particle colour lerp.
fn lerp_color(start: [u8; 4], end: [u8; 4], t: f32) -> [f32; 4] {
    let s = color_to_f32(start);
    let e = color_to_f32(end);
    [
        lerp(s[0], e[0], t),
        lerp(s[1], e[1], t),
        lerp(s[2], e[2], t),
        lerp(s[3], e[3], t),
    ]
}

/// Truncate a non-negative `f32` into a `u8`, saturating at the range ends — for
/// packing an alpha value into the procedural sprite.
///
/// `pub` because `sl_viewer_render_fixtures` packs its procedurally computed
/// sculpt map with it: the conversion is the same one, and a second copy would
/// be a second place to get the clamp wrong.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "value pre-clamped to 0..=255; truncate-toward-zero for a colour byte"
)]
#[must_use]
pub const fn float_to_u8(value: f32) -> u8 {
    value.clamp(0.0, 255.0) as u8
}

/// Turn a cloud's live particles into the compact per-particle [`ParticleInstance`]
/// buffer the instanced render uploads — the CPU side of what was `build_cloud_mesh`.
/// The camera-facing billboard expansion (`LLVOPartGroup::getGeometry`, with the
/// `FOLLOW_VELOCITY` re-orientation) now lives in the vertex shader
/// ([`particle.wesl`](../particle.wesl)); each record just carries the particle's world
/// position, size, colour, velocity, and flags. Positions are in absolute Bevy world
/// space (the cloud entity has an identity transform).
///
/// Written into `out` in place rather than returned: this runs once per cloud per
/// frame, and clearing-and-extending the cloud's existing buffer reuses its
/// allocation where a fresh `Vec` would allocate one per cloud per frame.
fn build_cloud_instances(particles: &[Particle], out: &mut Vec<ParticleInstance>) {
    out.clear();
    out.extend(particles.iter().map(|part| ParticleInstance {
        position: part.pos.to_array(),
        scale: part.scale,
        color: part.color,
        velocity: part.velocity.to_array(),
        flags: part.flags,
        glow: part.glow,
    }));
}

/// The world-space centroid of a cloud's live particles — the transparency sort key for
/// the cloud (its entity sits at the origin, so the entity transform is no help),
/// falling back to `default` (the source position) for an empty cloud.
fn cloud_centroid(particles: &[Particle], default: Vec3) -> Vec3 {
    let count = particles.len();
    if count == 0 {
        return default;
    }
    let mut sum = Vec3::ZERO;
    for part in particles {
        sum = v_add(sum, part.pos);
    }
    let inv = 1.0 / f32::from(u16::try_from(count).unwrap_or(u16::MAX));
    v_scale(sum, inv)
}

/// The stores a particle cloud is painted from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the shared quad mesh, the
/// decoded textures a source's diffuse comes from, the image store it lands in,
/// the texture manager the fetch goes through, and the default image a source
/// with no texture falls back to.
#[expect(
    missing_debug_implementations,
    reason = "a `SystemParam` cannot derive Debug -- its fields are Bevy store \
              handles, none of which implements it"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct ParticleStores<'w> {
    /// The shared instanced quad every cloud draws.
    quad: Res<'w, ParticleQuad>,
    /// The decoded textures a source's diffuse is resolved in.
    store: Res<'w, DecodedTextures>,
    /// The image store those decode into.
    images: ResMut<'w, Assets<Image>>,
    /// The texture manager the fetch goes through.
    manager: ResMut<'w, TextureManager>,
    /// The fallback image for a source with no texture.
    default_image: Res<'w, DefaultParticleImage>,
}

/// What paces and gates the particle drive, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the live particle cap, the
/// HUD-particle override, and the throttle behind the live-count diagnostic.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct ParticleTuning<'w, 's> {
    /// The live particle cap (`RenderMaxPartCount`); absent in the gallery app,
    /// which falls back to the built-in default.
    settings: Option<Res<'w, ViewerSettings>>,
    /// `SL_VIEWER_DISABLE_HUD_PARTICLES` (P35.4): the reference's
    /// `RenderHUDParticles` flag, mirrored. Defaulted on (HUD particles emit).
    overrides: Res<'w, RenderOverrides>,
    /// The texture `@setcam_textures` draws every in-world particle with.
    rlv: Option<Res<'w, sl_viewer_world_api::rlv::RlvRenderOverrides>>,
    /// A throttle so the live-count diagnostic logs periodically, not every frame.
    log_timer: Local<'s, f32>,
}

/// Drive the particle simulation and render (P30.2): for every live particle
/// source, advance its emitter and particles this frame and rebuild its
/// camera-facing billboard mesh.
///
/// Sources gain a [`Cloud`] the first frame they appear and lose it when the
/// [`ObjectParticleSystem`] component is removed — a source toggled off in-world,
/// or its object gone (which takes the `Cloud` with it). This system only sees
/// sources that still *have* an `ObjectParticleSystem`, so both the leftover
/// `Cloud` of a source toggled off in-world and the render entity left behind are
/// reaped by [`retire_orphaned_clouds`]. The whole simulation is bounded by
/// `MAX_PARTICLES`; particles beyond the cap are simply not emitted.
#[expect(
    clippy::type_complexity,
    reason = "a Bevy query's fetched components are inherently a tuple"
)]
pub fn drive_particles(
    time: Res<Time>,
    mut commands: Commands,
    mut sources: Query<(
        Entity,
        &ObjectParticleSystem,
        &GlobalTransform,
        Option<&RenderLayers>,
        Option<&mut Cloud>,
    )>,
    // The cloud *render* entities, so this frame's instance buffer and draw
    // parameters are rewritten in place rather than re-inserted (and reallocated)
    // every frame. Disjoint from `sources`: a render entity is never a source.
    mut renders: Query<(&mut ParticleInstances, &mut ParticleDrawParams)>,
    stores: ParticleStores,
    tuning: ParticleTuning,
) {
    let ParticleStores {
        quad,
        store,
        mut images,
        mut manager,
        default_image,
    } = stores;
    let ParticleTuning {
        settings,
        overrides,
        rlv,
        mut log_timer,
    } = tuning;
    let hud_disabled = overrides.hud_particles_disabled;
    let forced_texture = rlv.as_deref().and_then(|rlv| rlv.forced_texture);
    // One clamped step drives both the emitter and the integration, mirroring the
    // reference's single `llmin(..., 0.1f)` — see [`MAX_SIM_DT`].
    let dt = sim_dt(time.delta_secs());
    let max_particles = particle_cap(settings.as_deref());

    // The Second Life-space source rotation is recovered from the Bevy world
    // rotation by undoing the basis change.
    let basis_inv = sl_to_bevy_rotation().inverse();

    // A running live-particle count across all clouds, so the global cap is
    // respected as each source emits.
    let mut total: usize = 0;
    // How many sources are simulating, for the periodic diagnostic below.
    let mut simulating: usize = 0;

    for (entity, ops, global, layers, cloud) in &mut sources {
        let system = &ops.system;
        let src = global.translation();
        let q_sl = basis_inv.mul_quat(global.rotation());
        let is_hud = on_hud_layer(layers);
        // A HUD source is suppressed entirely when HUD particles are disabled: it
        // drops its `Cloud`, and `retire_orphaned_clouds` reaps the render entity.
        if is_hud && hud_disabled {
            if cloud.is_some() {
                commands.entity(entity).remove::<Cloud>();
            }
            continue;
        }
        simulating = simulating.saturating_add(1);
        // Ensure a cloud exists for this source, spawning its render entity on first
        // sight. Every cloud instances the one shared quad mesh; a HUD source's entity
        // goes on the HUD render layer, so the HUD camera draws it (and the fly camera
        // does not) — `queue_particles` scopes the draw to the matching view. The
        // per-frame instance / draw-parameter components are inserted below (not in the
        // spawn bundle), so a cloud spawned this frame carries them the same frame.
        //
        // A source seen for the first time gets its `Cloud` through `Commands`, so it
        // is not in the query until the next frame — the seed value is simulated (and
        // rendered) locally this frame and handed over at the end of the iteration.
        let mut seeded: Option<Cloud> = None;
        let cloud: &mut Cloud = match cloud {
            Some(cloud) => cloud.into_inner(),
            None => seeded.insert(Cloud {
                emitter: Emitter::new(entity.to_bits()),
                particles: Vec::new(),
                entity: spawn_cloud_entity(&mut commands, &quad, entity, is_hud),
                system: system.clone(),
                shown: shown_sprite(system.texture_id, forced_texture, is_hud),
                texture: default_image.0.clone(),
                texture_applied: false,
                visible: false,
                is_hud,
                history: CloudHistory::default(),
            }),
        };

        // The HUD classification can arrive a frame after the cloud is spawned (the
        // source's HUD layer propagates down in `PostUpdate`): move the cloud entity
        // onto (or off) the HUD layer when it flips (the `unlit` choice is re-derived
        // into `ParticleDrawParams` every frame below, so nothing else needs updating).
        if cloud.is_hud != is_hud {
            cloud.is_hud = is_hud;
            if is_hud {
                commands
                    .entity(cloud.entity)
                    .insert(RenderLayers::layer(HUD_RENDER_LAYER));
            } else {
                commands.entity(cloud.entity).remove::<RenderLayers>();
            }
        }

        // A re-tuned source (a fresh `llParticleSystem`) is taken in place.
        if cloud.system != *system {
            retune(cloud, system);
        }
        // The sprite drawn: the source's own, or the one `@setcam_textures`
        // forces on every particle but a HUD's (the reference swaps the
        // texture of each `LL_VO_PART_GROUP`, attachments' included, and leaves
        // `LL_VO_HUD_PART_GROUP` alone).
        let shown = shown_sprite(system.texture_id, forced_texture, is_hud);
        if cloud.shown != shown {
            cloud.shown = shown;
            cloud.texture_applied = false;
            cloud.texture = default_image.0.clone();
        }

        // Advance the existing particles (dropping the dead), then emit this
        // frame's bursts. A `TARGET_*` source has no resolved target object here,
        // so it falls back to its own position (the reference's own fallback).
        cloud
            .particles
            .retain_mut(|part| part.integrate(dt, src, src));
        total = total.saturating_add(cloud.particles.len());
        cloud.emitter.emit(
            system,
            dt,
            src,
            q_sl,
            EmitInto {
                particles: &mut cloud.particles,
                total: &mut total,
                cap: max_particles,
            },
        );

        // Resolve the source's diffuse texture through the shared pipeline (or keep
        // the default sprite), recording it on the cloud once it decodes.
        apply_cloud_texture(cloud, &mut manager, &store, &mut images, &default_image);

        // Update the per-frame render inputs on the cloud entity: the compact instance
        // buffer (the GPU expands each particle into a camera-facing billboard) and the
        // draw parameters (texture, blend, lit/unlit, sort centre). The render world
        // extracts both every frame, so writing them in place is enough; a cloud
        // entity spawned this same frame is not in `renders` yet and gets them through
        // `Commands` instead, so it carries them from its first frame.
        let sort_center = cloud_centroid(&cloud.particles, src);
        let params = ParticleDrawParams {
            texture: cloud.texture.clone(),
            blend: particle_blend(system),
            unlit: is_unlit(system, is_hud),
            sort_center,
        };
        if let Ok((mut instances, mut draw_params)) = renders.get_mut(cloud.entity) {
            // In place: `clear()` + `extend` reuses the cloud's existing allocation
            // rather than dropping it for a fresh one each frame.
            build_cloud_instances(&cloud.particles, &mut instances.instances);
            *draw_params = params;
        } else {
            let mut instances = Vec::new();
            build_cloud_instances(&cloud.particles, &mut instances);
            commands
                .entity(cloud.entity)
                .insert((ParticleInstances { instances }, params));
        }

        // An empty (zero-particle) cloud is hidden — kept out of the render queue —
        // rather than drawn with a zero-length instance buffer. Visibility is only
        // rewritten on a change.
        let want_visible = !cloud.particles.is_empty();
        cloud.history.note_frame(cloud.visible, want_visible);
        if cloud.visible != want_visible {
            cloud.visible = want_visible;
            let visibility = if want_visible {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            commands.entity(cloud.entity).insert(visibility);
        }

        // Hand a freshly seeded cloud to its source entity; from the next frame it
        // arrives through the query like every other.
        if let Some(cloud) = seeded {
            commands.entity(entity).insert(cloud);
        }
    }

    // Periodic live-count diagnostic: how many sources and particles the sim holds.
    *log_timer += dt;
    if *log_timer >= 2.0 {
        *log_timer = 0.0;
        debug!("particle sim: {simulating} source cloud(s), {total} live particle(s)");
    }
}

/// Take a re-tuned particle system into a source's cloud in place, as the
/// reference's `LLViewerPartSourceScript::unpackPSS` re-unpacks an existing
/// source: the particles already out keep flying (each carries its own
/// parameters), the emitter's timing starts over only when a source with a
/// finite life had its max age or start age changed (so a new life begins), and
/// the sprite is resolved again only when the system names another one.
///
/// Every object update carries the particle block again, and Second Life's
/// can differ from the last without the script having called
/// `llParticleSystem`: clearing the particles and restarting the emitter on any
/// difference, as this did, drained a steady stream to a few particles at each
/// update there.
///
/// A changed texture is not handled here: the sprite the cloud is drawn with
/// is compared on its own every frame ([`shown_sprite`]), since
/// `@setcam_textures` changes it without the system changing.
fn retune(cloud: &mut Cloud, system: &ParticleSystem) {
    debug!(
        "particle source re-tuned: was {:?}, now {:?}",
        cloud.system, system
    );
    // The reference's exact `!=` on the two ages, as bit patterns.
    let new_life = system.max_age != 0.0
        && (cloud.system.max_age.to_bits() != system.max_age.to_bits()
            || cloud.system.start_age.to_bits() != system.start_age.to_bits());
    if new_life {
        cloud.emitter.start_over();
        cloud.history.note_restart();
    }
    cloud.system = system.clone();
}

/// The sprite a cloud is drawn with: `forced` (the texture
/// `@setcam_textures` draws everything with) for an in-world source, else the
/// source's own `named` texture; `None` is the default soft blob. A HUD
/// source keeps its own.
fn shown_sprite(
    named: Option<TextureKey>,
    forced: Option<TextureKey>,
    is_hud: bool,
) -> Option<TextureKey> {
    if is_hud { named } else { forced.or(named) }
}

/// Spawn the world-space render entity for a particle source's cloud, returning
/// its entity.
///
/// It is deliberately **not** a child of the source: a cloud's particles are in
/// absolute world coordinates, so inheriting the source's transform would move the
/// whole stream with the emitter. [`CloudOf`] carries the link the hierarchy would
/// otherwise have given us, so [`retire_orphaned_clouds`] can reap it.
fn spawn_cloud_entity(
    commands: &mut Commands,
    quad: &ParticleQuad,
    source: Entity,
    is_hud: bool,
) -> Entity {
    let mut cloud_commands = commands.spawn((
        Mesh3d(quad.mesh.clone()),
        Transform::IDENTITY,
        // Starts hidden: no particles yet. Flipped to visible once it has any,
        // which is also what keeps an idle cloud out of the render queue.
        Visibility::Hidden,
        NotShadowCaster,
        // The billboards live in the per-particle instance buffer, not the
        // shared quad's `Aabb` (which sits at the origin), so without this the
        // quad would frustum-cull the whole cloud from every viewpoint (the
        // way `objects.rs` opts its dynamic meshes out).
        NoFrustumCulling,
        // Every cloud instances the *same* shared quad mesh through the same
        // pipeline, so Bevy's GPU-preprocessing batcher would merge sort-adjacent
        // clouds into one draw — and our custom draw reads one cloud's instance
        // buffer per item, so a merged draw would render only the first cloud and
        // drop the rest. Because the sort order is camera-dependent, that showed
        // as whole streams flickering in and out as the camera moved. Opting each
        // cloud out of automatic batching gives every cloud its own draw (its own
        // instance buffer) while leaving the rest of the scene's indirect drawing
        // untouched.
        NoAutomaticBatching,
        // Named so a diagnostic — or `sl_client_bevy_viewer::render_test`'s checks —
        // can say "the particle cloud" rather than an entity id the
        // reader has no way to resolve. The cloud is spawned here rather
        // than by whatever created the source, so this is the only place
        // that knows what it is.
        Name::new("particle-cloud"),
        CloudOf(source),
    ));
    if is_hud {
        cloud_commands.insert(RenderLayers::layer(HUD_RENDER_LAYER));
    }
    cloud_commands.id()
}

/// Retire every cloud whose source is no longer simulating — its object despawned
/// (taking the [`Cloud`] with it), it stopped being a particle source
/// ([`ObjectParticleSystem`] removed), or HUD particles are disabled and it is a
/// HUD source.
///
/// Two things go, because the ECS keeps neither for us:
///
/// - the **render entity**, which is not a child of its source (see
///   `spawn_cloud_entity`), so nothing despawns it when the source goes;
/// - the source's own [`Cloud`], when the object outlives its particle system —
///   `llParticleSystem([])` drops the [`ObjectParticleSystem`] while the prim stays,
///   and [`drive_particles`] only sees sources that still have one, so the cloud's
///   particle `Vec`, cloned [`ParticleSystem`] and texture handle would otherwise
///   sit on the prim until it despawns. A source that starts emitting again is
///   simply seeded afresh.
///
/// A source whose object despawned needs neither: the `Cloud` went with the entity.
pub fn retire_orphaned_clouds(
    mut commands: Commands,
    renders: Query<(Entity, &CloudOf)>,
    simulating: Query<(), (With<Cloud>, With<ObjectParticleSystem>)>,
    stopped: Query<Entity, (With<Cloud>, Without<ObjectParticleSystem>)>,
) {
    for (render, source) in &renders {
        if simulating.get(source.0).is_err() {
            commands.entity(render).try_despawn();
        }
    }
    for source in &stopped {
        commands.entity(source).remove::<Cloud>();
    }
}

/// Resolve a cloud's diffuse texture: request the sprite it is drawn with
/// (`Cloud::shown`) through the shared pipeline and record it on the cloud once
/// it decodes, or keep the procedural default sprite when there is none. The
/// recorded handle is carried into [`ParticleDrawParams`], from which the render
/// world builds the cloud's material bind group (rebuilt only when the handle
/// changes).
fn apply_cloud_texture(
    cloud: &mut Cloud,
    manager: &mut TextureManager,
    store: &DecodedTextures,
    images: &mut Assets<Image>,
    default_image: &DefaultParticleImage,
) {
    if cloud.texture_applied {
        return;
    }
    match cloud.shown {
        Some(texture_id) => {
            // Boosted like an avatar texture so a visible emitter's sprite loads
            // promptly rather than queued behind nearer prims.
            manager.request_boosted(texture_id, AVATAR_BOOST_PRIORITY);
            if let Some(decoded) = store.get(texture_id) {
                // A sprite is a picture, and it repeats like every other texture
                // here. The reference samples particle textures clamped
                // (`TAM_CLAMP`), but a billboard quad's UVs span exactly
                // `[0, 1]`, so nothing ever samples off the end and the
                // difference is unobservable — see [`default_particle_image`].
                cloud.texture = images.add(upload_decoded(decoded, TextureUpload::WORLD_COLOR));
                cloud.texture_applied = true;
            }
        }
        None => {
            // No named texture: the default sprite is final.
            cloud.texture = default_image.0.clone();
            cloud.texture_applied = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CloudHistory, MAX_PARTICLES, ObjectParticleSystem, SETTING_MAX_PARTICLES, particle_cap,
        register_settings,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{Object, ParticleSystem, Vector};
    use sl_viewer_settings::ViewerSettings;
    use sl_viewer_world_api::particles_from_object;

    /// The particle cap reads the setting, falling back to the built-in default
    /// when the store is absent (the gallery app) or unset.
    #[test]
    fn particle_cap_reads_setting_or_falls_back() {
        assert_eq!(particle_cap(None), MAX_PARTICLES);
        let mut settings = ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
        register_settings(&mut settings);
        assert_eq!(particle_cap(Some(&settings)), 4096);
        settings.set(
            sl_settings::Scope::Global,
            SETTING_MAX_PARTICLES,
            sl_settings::SettingValue::U32(1024),
        );
        assert_eq!(particle_cap(Some(&settings)), 1024);
    }

    /// A minimal plain prim object with no particle system — the fixture the
    /// particle tests decorate.
    fn bare_object() -> Object {
        use sl_client_bevy::{
            CircuitId, ObjectMotion, RegionHandle, RegionLocalObjectId, Rotation, Uuid,
        };
        // A fresh zero vector per use (`Vector` derives neither `Copy` nor
        // `Default`).
        const fn zero() -> Vector {
            Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }
        }
        Object {
            region_handle: RegionHandle(0),
            local_id: RegionLocalObjectId(1),
            circuit: CircuitId::new(1),
            full_id: Uuid::from_u128(1).into(),
            parent_id: RegionLocalObjectId(0),
            pcode: 9,
            state: 0,
            crc: 0,
            material: 0,
            click_action: 0,
            update_flags: 0,
            scale: Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            motion: ObjectMotion {
                position: zero(),
                velocity: zero(),
                acceleration: zero(),
                rotation: Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
                angular_velocity: zero(),
                collision_plane: None,
            },
            owner_id: Uuid::from_u128(0),
            sound: Uuid::from_u128(0),
            gain: 0.0,
            sound_flags: 0,
            sound_radius: 0.0,
            text: String::new(),
            text_color: [0; 4],
            name_value: String::new(),
            media_url: None,
            texture_entry: Vec::new(),
            texture_anim: Vec::new(),
            texture_animation: None,
            shape: sl_client_bevy::PrimShapeParams::default(),
            particle_system: Vec::new(),
            particles: None,
            data: Vec::new(),
            extra_params: Vec::new(),
            extra: sl_client_bevy::ObjectExtraParams::default(),
            properties: None,
            joint_type: 0,
            joint_pivot: zero(),
            joint_axis_or_anchor: zero(),
        }
    }

    /// A minimal live particle system (non-zero CRC) with defaulted particle
    /// template fields.
    fn live_system() -> ParticleSystem {
        use sl_client_bevy::particle_pattern;
        ParticleSystem {
            crc: 0xABCD,
            flags: 0,
            pattern: particle_pattern::EXPLODE,
            max_age: 0.0,
            start_age: 0.0,
            inner_angle: 0.0,
            outer_angle: 0.0,
            burst_rate: 0.1,
            burst_radius: 1.0,
            burst_speed_min: 1.0,
            burst_speed_max: 1.0,
            burst_part_count: 4,
            angular_velocity: Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            acceleration: Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            texture_id: None,
            target_id: None,
            part_flags: 0,
            part_max_age: 2.0,
            part_start_color: [255; 4],
            part_end_color: [255; 4],
            part_start_scale: [1.0, 1.0],
            part_end_scale: [1.0, 1.0],
            part_start_glow: 0.0,
            part_end_glow: 0.0,
            part_blend_func_source: 7,
            part_blend_func_dest: 9,
        }
    }

    /// An object with no particle system is not a source.
    #[test]
    fn no_particle_system_is_none() {
        assert_eq!(particles_from_object(&bare_object()), None);
    }

    /// A live (non-zero CRC) particle system decodes into a component carrying it.
    #[test]
    fn live_system_becomes_a_component() {
        let mut object = bare_object();
        let system = live_system();
        object.particles = Some(system.clone());
        assert_eq!(
            particles_from_object(&object),
            Some(ObjectParticleSystem { system })
        );
    }

    /// A null system (CRC zero — the `llParticleSystem([])` stop sentinel) is not
    /// a live source, so it clears rather than attaches a dead emitter.
    #[test]
    fn null_system_is_none() {
        let mut object = bare_object();
        let mut system = live_system();
        system.crc = 0;
        object.particles = Some(system);
        assert_eq!(particles_from_object(&object), None);
    }

    // -----------------------------------------------------------------------
    // P30.2 simulation tests.
    // -----------------------------------------------------------------------

    use super::{
        EmitInto, Emitter, Particle, Rng, build_cloud_instances, cloud_centroid, is_unlit,
        part_flags, particle_blend,
    };
    use bevy::math::{Quat, Vec3};
    use sl_viewer_kit::particle_render::{ParticleBlend, ParticleBlendFactor};

    /// The seed the emitter tests use, so the pseudo-random sequence is fixed.
    const TEST_SEED: u64 = 0x1234_5678;

    /// The RNG is deterministic (same seed → same stream) and stays in `[0, 1)`.
    #[test]
    fn rng_is_deterministic_and_bounded() {
        let mut a = Rng::new(TEST_SEED);
        let mut b = Rng::new(TEST_SEED);
        for _ in 0..1000 {
            let x = a.frand();
            assert!((0.0..1.0).contains(&x), "frand {x} out of range");
            assert_eq!(x.to_bits(), b.frand().to_bits());
        }
    }

    /// The RNG's unit vector is (near) unit length.
    #[test]
    fn rng_unit_vector_is_normalised() {
        let mut rng = Rng::new(TEST_SEED);
        for _ in 0..100 {
            let v = rng.unit_vector();
            assert!((v.length() - 1.0).abs() < 1.0e-4, "|{v:?}| != 1");
        }
    }

    /// A source emits its first burst immediately (the reference's `first_run`) and
    /// then one burst per `burst_rate` of elapsed time.
    #[test]
    fn emitter_bursts_on_schedule() {
        let system = live_system(); // EXPLODE, burst_rate 0.1, burst_part_count 4.
        let mut emitter = Emitter::new(TEST_SEED);
        let mut particles: Vec<Particle> = Vec::new();
        let mut total = 0_usize;
        // A tiny first step still fires the immediate first burst → 4 particles.
        emitter.emit(
            &system,
            0.01,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        assert_eq!(particles.len(), 4);
        assert_eq!(total, 4);
        // A step covering three more burst intervals fires three more bursts.
        emitter.emit(
            &system,
            0.3,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        assert_eq!(particles.len(), 16);
    }

    /// Emission stops at the global cap, never overshooting it.
    #[test]
    fn emitter_respects_the_cap() {
        let mut system = live_system();
        system.burst_part_count = 10;
        let mut emitter = Emitter::new(TEST_SEED);
        let mut particles: Vec<Particle> = Vec::new();
        let mut total = 4090_usize; // 6 slots left under a 4096 cap.
        emitter.emit(
            &system,
            0.01,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        assert_eq!(total, 4096);
        assert_eq!(particles.len(), 6);
    }

    /// A source with a finite `max_age` stops emitting once it outlives it.
    #[test]
    fn emitter_dies_at_max_age() {
        let mut system = live_system();
        system.max_age = 0.5;
        let mut emitter = Emitter::new(TEST_SEED);
        let mut particles: Vec<Particle> = Vec::new();
        let mut total = 0_usize;
        emitter.emit(
            &system,
            0.1,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        let after_first = particles.len();
        assert!(after_first > 0);
        // Step well past the source's max age: no further particles, ever.
        emitter.emit(
            &system,
            1.0,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        emitter.emit(
            &system,
            1.0,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut particles,
                total: &mut total,
                cap: 4096,
            },
        );
        assert_eq!(particles.len(), after_first);
    }

    /// The `DROP` pattern launches at the source with no velocity.
    #[test]
    fn drop_launches_at_source_still() {
        let mut system = live_system();
        system.pattern = sl_client_bevy::particle_pattern::DROP;
        let mut emitter = Emitter::new(TEST_SEED);
        let src = Vec3::new(5.0, 6.0, 7.0);
        let (pos, vel) = emitter.launch(&system, src, Quat::IDENTITY);
        assert!(pos.abs_diff_eq(src, 1.0e-6));
        assert!(vel.abs_diff_eq(Vec3::ZERO, 1.0e-6));
    }

    /// The `EXPLODE` pattern launches within the burst radius at the burst speed.
    #[test]
    fn explode_launches_within_radius_at_speed() {
        let system = live_system(); // EXPLODE, radius 1, speed exactly 1.
        let mut emitter = Emitter::new(TEST_SEED);
        for _ in 0..50 {
            let (pos, vel) = emitter.launch(&system, Vec3::ZERO, Quat::IDENTITY);
            assert!((pos.length() - system.burst_radius).abs() < 1.0e-3);
            assert!((vel.length() - 1.0).abs() < 1.0e-3);
        }
    }

    /// A straight-up `ANGLE` cone (zero angles, "new angle") launches along Bevy
    /// `+Y` — Second Life `+Z` (up) carried through the basis change.
    #[test]
    fn angle_zero_launches_up() {
        let mut system = live_system();
        system.pattern = sl_client_bevy::particle_pattern::ANGLE;
        system.flags = super::LL_PART_USE_NEW_ANGLE;
        system.inner_angle = 0.0;
        system.outer_angle = 0.0;
        system.burst_speed_min = 2.0;
        system.burst_speed_max = 2.0;
        let mut emitter = Emitter::new(TEST_SEED);
        let (_pos, vel) = emitter.launch(&system, Vec3::ZERO, Quat::IDENTITY);
        assert!(
            vel.abs_diff_eq(Vec3::new(0.0, 2.0, 0.0), 1.0e-4),
            "vel {vel:?}"
        );
    }

    /// A default (flag-less) particle just drifts under its velocity and ages out.
    #[test]
    fn particle_moves_and_dies() {
        let mut part = Particle {
            pos: Vec3::ZERO,
            velocity: Vec3::new(1.0, 0.0, 0.0),
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 1.0,
            flags: 0,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [1.0; 4],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        assert!(part.integrate(0.5, Vec3::ZERO, Vec3::ZERO));
        assert!(part.pos.abs_diff_eq(Vec3::new(0.5, 0.0, 0.0), 1.0e-6));
        // Past its max age it dies.
        assert!(!part.integrate(0.6, Vec3::ZERO, Vec3::ZERO));
    }

    /// A `BOUNCE` particle reflects off the source's up-plane.
    #[test]
    fn particle_bounces_off_source_plane() {
        let mut part = Particle {
            pos: Vec3::new(0.0, 1.0, 0.0),
            velocity: Vec3::new(0.0, -10.0, 0.0),
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 100.0,
            flags: part_flags::BOUNCE,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [1.0; 4],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        // A big step drives it below the source plane (y=0); it should reflect up.
        assert!(part.integrate(1.0, Vec3::ZERO, Vec3::ZERO));
        assert!(
            part.pos.y >= 0.0,
            "did not bounce back above the plane: {:?}",
            part.pos
        );
        assert!(part.velocity.y > 0.0, "velocity not reflected upward");
    }

    /// Colour interpolates from start to end over the life when flagged.
    #[test]
    fn colour_interpolates_when_flagged() {
        let mut part = Particle {
            pos: Vec3::ZERO,
            velocity: Vec3::ZERO,
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 1.0,
            flags: part_flags::INTERP_COLOR,
            start_color: [0, 0, 0, 255],
            end_color: [255, 255, 255, 255],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        // Half a unit-life step → half-grey.
        assert!(part.integrate(0.5, Vec3::ZERO, Vec3::ZERO));
        for (channel, value) in part.color.iter().take(3).enumerate() {
            assert!((value - 0.5).abs() < 1.0e-3, "channel {channel} = {value}");
        }
    }

    /// The instance builder emits one compact record per particle, carrying its world
    /// position, size, colour, velocity, and flags verbatim (the GPU expands the
    /// billboard).
    #[test]
    fn instances_are_one_per_particle() {
        // A `FOLLOW_VELOCITY` (0x20) particle: the CPU carries the raw flag bits through
        // to the instance verbatim; the billboard re-orientation it selects is applied
        // GPU-side in `particle.wesl`.
        let flags = part_flags::BOUNCE | 0x20;
        let part = Particle {
            pos: Vec3::new(1.0, 2.0, 10.0),
            velocity: Vec3::new(0.0, 3.0, 0.0),
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 1.0,
            flags,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [2.0, 3.0],
            end_scale: [2.0, 3.0],
            color: [0.25, 0.5, 0.75, 1.0],
            scale: [2.0, 3.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        let particles = vec![part.clone(), part];
        let mut instances = Vec::new();
        build_cloud_instances(&particles, &mut instances);
        assert_eq!(instances.len(), 2);
        let Some(first) = instances.first() else {
            unreachable!("two instances were built")
        };
        // The fields are carried across verbatim (no arithmetic). Compare element-wise
        // with a tolerance (destructuring rather than indexing) rather than a bit-exact
        // float-array `==`, which clippy's `float_cmp` rightly flags even for
        // exactly-set values.
        let close = |a: f32, b: f32| (a - b).abs() < 1.0e-6;
        let [px, py, pz] = first.position;
        assert!(
            close(px, 1.0) && close(py, 2.0) && close(pz, 10.0),
            "position"
        );
        let [sx, sy] = first.scale;
        assert!(close(sx, 2.0) && close(sy, 3.0), "scale");
        let [cr, cg, cb, ca] = first.color;
        assert!(
            close(cr, 0.25) && close(cg, 0.5) && close(cb, 0.75) && close(ca, 1.0),
            "color"
        );
        let [vx, vy, vz] = first.velocity;
        assert!(
            close(vx, 0.0) && close(vy, 3.0) && close(vz, 0.0),
            "velocity"
        );
        assert_eq!(first.flags, flags);
        // Every instance record's position is finite (the harness-guarded invariant).
        for instance in &instances {
            for component in instance.position {
                assert!(component.is_finite(), "instance position not finite");
            }
        }
    }

    /// The sort centroid is the mean particle position, falling back to the source
    /// position for an empty cloud.
    #[test]
    fn centroid_is_the_particle_mean() {
        assert_eq!(
            cloud_centroid(&[], Vec3::new(5.0, 6.0, 7.0)),
            Vec3::new(5.0, 6.0, 7.0)
        );
        let make = |pos| Particle {
            pos,
            velocity: Vec3::ZERO,
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 1.0,
            flags: 0,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [1.0; 4],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        let particles = vec![
            make(Vec3::new(0.0, 0.0, 0.0)),
            make(Vec3::new(2.0, 4.0, 6.0)),
        ];
        let centroid = cloud_centroid(&particles, Vec3::ZERO);
        assert!(centroid.abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1.0e-6));
    }

    /// A second build into the same buffer replaces its contents and keeps its
    /// allocation — the per-frame reuse `drive_particles` relies on.
    #[test]
    fn instances_are_built_in_place() {
        let make = |y| Particle {
            pos: Vec3::new(0.0, y, 0.0),
            velocity: Vec3::ZERO,
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 1.0,
            flags: 0,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [1.0; 4],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };
        let mut instances = Vec::new();
        build_cloud_instances(&[make(1.0), make(2.0), make(3.0)], &mut instances);
        assert_eq!(instances.len(), 3);
        let capacity = instances.capacity();

        // A shrunken cloud: the stale third record is gone, not left behind, and
        // the buffer the render world uploads is still the same allocation.
        build_cloud_instances(&[make(9.0)], &mut instances);
        assert_eq!(instances.len(), 1);
        assert_eq!(instances.capacity(), capacity, "the allocation was reused");
        let Some(only) = instances.first() else {
            unreachable!("one instance was built")
        };
        let [_, py, _] = only.position;
        assert!(
            (py - 9.0).abs() < 1.0e-6,
            "the fresh particle, not a stale one"
        );
    }

    /// The simulation step is capped at the reference's `0.1f`, so a frame hitch
    /// advances the sim by one ordinary step rather than the whole gap.
    #[test]
    fn the_simulation_step_is_capped() {
        let close = |a: f32, b: f32| (a - b).abs() < 1.0e-6;
        assert!(
            close(super::sim_dt(1.0 / 60.0), 1.0 / 60.0),
            "an ordinary frame"
        );
        assert!(close(super::sim_dt(2.5), super::MAX_SIM_DT), "a long hitch");
        assert!(
            close(super::sim_dt(f32::NAN), super::MAX_SIM_DT),
            "a NaN delta"
        );
    }

    /// A `BOUNCE` is a position mirror about the source plane, so how far past it a
    /// particle is thrown is exactly how far the step carried it through: capped,
    /// no more than one step's travel; across a whole hitch in one step, metres in
    /// a single frame. That is what the cap buys.
    #[test]
    fn a_bounce_particle_survives_a_frame_hitch() {
        let src = Vec3::ZERO;
        let launch = || Particle {
            pos: Vec3::new(0.0, 1.0, 0.0),
            velocity: Vec3::new(0.0, -5.0, 0.0),
            accel: Vec3::ZERO,
            age: 0.0,
            max_age: 100.0,
            flags: part_flags::BOUNCE,
            start_color: [255; 4],
            end_color: [255; 4],
            start_scale: [1.0, 1.0],
            end_scale: [1.0, 1.0],
            color: [1.0; 4],
            scale: [1.0, 1.0],
            start_glow: 0.0,
            end_glow: 0.0,
            glow: 0.0,
            pos_offset: Vec3::ZERO,
        };

        // Falling at 5 m/s, a capped step moves the particle 0.5 m — and a step
        // that crosses the plane is mirrored back through it, so it moves no
        // further than that either.
        let step = 5.0 * super::MAX_SIM_DT;

        // One unclamped second: 4 m below the plane in a single step, mirrored to
        // 4 m above it, so the particle teleports 3 m in one frame.
        let mut hitched = launch();
        let before = hitched.pos;
        assert!(
            hitched.integrate(1.0, src, src),
            "the particle is still alive"
        );
        assert!(
            hitched.pos.distance(before) > step,
            "an unclamped step moved the particle {} m in one frame",
            hitched.pos.distance(before)
        );

        // The same second in capped steps: every step, bounce included, stays
        // within one step's travel.
        let mut capped = launch();
        for _ in 0..10 {
            let before = capped.pos;
            assert!(
                capped.integrate(super::sim_dt(1.0), src, src),
                "the particle is still alive"
            );
            assert!(
                capped.pos.distance(before) <= step + 1.0e-4,
                "a capped step moved the particle {} m",
                capped.pos.distance(before)
            );
        }
    }

    /// A cloud carries its system's own blend pair, source factor included: the
    /// usual additive system `(SOURCE_ALPHA, ONE)` keeps its `SOURCE_ALPHA`, so it
    /// adds `rgb * alpha` rather than `rgb`, and is drawn unlit; an ordinary alpha
    /// system blends source-over and (absent the emissive flag) is lit.
    #[test]
    fn blend_mode_follows_the_blend_function() {
        let mut additive = live_system();
        additive.part_blend_func_dest = 0; // LL_PART_BF_ONE
        assert_eq!(
            particle_blend(&additive),
            ParticleBlend {
                source: ParticleBlendFactor::SourceAlpha,
                destination: ParticleBlendFactor::One,
            }
        );
        assert!(is_unlit(&additive, false));

        let mut full_weight = live_system();
        full_weight.part_blend_func_source = 0;
        full_weight.part_blend_func_dest = 0;
        assert_eq!(
            particle_blend(&full_weight),
            ParticleBlend {
                source: ParticleBlendFactor::One,
                destination: ParticleBlendFactor::One,
            }
        );

        let alpha = live_system(); // (7, 9): source alpha, one minus source alpha.
        assert_eq!(particle_blend(&alpha), ParticleBlend::ALPHA);
        assert!(!is_unlit(&alpha, false));
    }

    /// A HUD cloud is always drawn unlit — no light is on the HUD render layer, so a
    /// lit HUD material would render black — regardless of its blend function.
    #[test]
    fn hud_clouds_are_always_unlit() {
        let alpha = live_system(); // an ordinary alpha system: lit in the world…
        assert!(!is_unlit(&alpha, false));
        assert!(is_unlit(&alpha, true), "…but unlit on the HUD");
    }

    /// A cloud's render entity is reaped when its source stops simulating —
    /// whether the source despawned (which takes the `Cloud` component with it,
    /// the case the old side map had to notice by hand) or merely stopped being a
    /// particle source.
    #[test]
    fn orphaned_cloud_renders_are_retired() -> Result<(), Box<dyn core::error::Error>> {
        use super::{Cloud, CloudOf, Emitter, retire_orphaned_clouds};
        use bevy::prelude::{App, Update};

        let mut app = App::new();
        app.add_systems(Update, retire_orphaned_clouds);

        // Two sources, each with a cloud and its separate render entity.
        let cloud_of = |source| Cloud {
            emitter: Emitter::new(0),
            particles: Vec::new(),
            entity: source,
            system: live_system(),
            shown: None,
            texture: bevy::prelude::Handle::default(),
            texture_applied: false,
            visible: false,
            is_hud: false,
            history: CloudHistory::default(),
        };
        let despawned = app
            .world_mut()
            .spawn((ObjectParticleSystem {
                system: live_system(),
            },))
            .id();
        app.world_mut()
            .entity_mut(despawned)
            .insert(cloud_of(despawned));
        let kept = app
            .world_mut()
            .spawn((ObjectParticleSystem {
                system: live_system(),
            },))
            .id();
        app.world_mut().entity_mut(kept).insert(cloud_of(kept));
        let orphan_render = app.world_mut().spawn(CloudOf(despawned)).id();
        let kept_render = app.world_mut().spawn(CloudOf(kept)).id();

        // Both sources are simulating: nothing is retired.
        app.update();
        app.world().get_entity(orphan_render)?;
        app.world().get_entity(kept_render)?;

        // The first source's object goes away entirely; its render entity follows.
        app.world_mut().entity_mut(despawned).despawn();
        app.update();
        assert!(
            app.world().get_entity(orphan_render).is_err(),
            "a despawned source's render entity is reaped"
        );
        app.world().get_entity(kept_render)?;

        // The second merely stops being a particle source (`llParticleSystem([])`).
        app.world_mut()
            .entity_mut(kept)
            .remove::<ObjectParticleSystem>();
        app.update();
        assert!(
            app.world().get_entity(kept_render).is_err(),
            "a source that stopped emitting has its render entity reaped"
        );
        // ...and the object, which is still very much in-world, does not go on
        // carrying the cloud's particles, system copy and texture handle.
        assert!(
            !app.world().entity(kept).contains::<Cloud>(),
            "a source that stopped emitting drops its cloud state"
        );
        Ok(())
    }

    /// A source that stops emitting and later starts again is seeded a fresh cloud:
    /// dropping the old one is a retirement, not a permanent disqualification.
    #[test]
    fn a_restarted_source_is_seeded_again() {
        use super::{Cloud, Emitter, retire_orphaned_clouds};
        use bevy::prelude::{App, Update};

        let mut app = App::new();
        app.add_systems(Update, retire_orphaned_clouds);
        let source = app
            .world_mut()
            .spawn(ObjectParticleSystem {
                system: live_system(),
            })
            .id();
        let cloud = Cloud {
            emitter: Emitter::new(0),
            particles: Vec::new(),
            entity: source,
            system: live_system(),
            shown: None,
            texture: bevy::prelude::Handle::default(),
            texture_applied: false,
            visible: false,
            is_hud: false,
            history: CloudHistory::default(),
        };
        app.world_mut().entity_mut(source).insert(cloud);

        // Stopped: the cloud is retired.
        app.world_mut()
            .entity_mut(source)
            .remove::<ObjectParticleSystem>();
        app.update();
        assert!(!app.world().entity(source).contains::<Cloud>());

        // Emitting again: `drive_particles` sees a source with no cloud, which is
        // exactly the first-sight case it seeds. Stand in for that seeding here and
        // check the retirement pass leaves a live source's cloud alone.
        app.world_mut()
            .entity_mut(source)
            .insert(ObjectParticleSystem {
                system: live_system(),
            });
        app.world_mut().entity_mut(source).insert(Cloud {
            emitter: Emitter::new(0),
            particles: Vec::new(),
            entity: source,
            system: live_system(),
            shown: None,
            texture: bevy::prelude::Handle::default(),
            texture_applied: false,
            visible: false,
            is_hud: false,
            history: CloudHistory::default(),
        });
        app.update();
        assert!(
            app.world().entity(source).contains::<Cloud>(),
            "a live source keeps the cloud it was seeded"
        );
    }

    /// A cloud's history counts the frames it showed particles in, each time
    /// it went empty after showing some, and each restart — and an empty
    /// cloud that never showed anything has not emptied.
    #[test]
    fn a_cloud_history_counts_shown_frames_emptyings_and_restarts() {
        let mut history = CloudHistory::default();
        // Seeded empty: nothing shown, nothing emptied.
        history.note_frame(false, false);
        assert_eq!(history, CloudHistory::default());
        // A steady stream: shown frame after frame.
        history.note_frame(false, true);
        history.note_frame(true, true);
        history.note_frame(true, true);
        assert_eq!(
            history,
            CloudHistory {
                shown_frames: 3,
                emptied: 0,
                restarts: 0,
            }
        );
        // A flicker: one frame empty, then shown again.
        history.note_frame(true, false);
        history.note_frame(false, false);
        history.note_frame(false, true);
        history.note_restart();
        assert_eq!(
            history,
            CloudHistory {
                shown_frames: 4,
                emptied: 1,
                restarts: 1,
            }
        );
    }

    /// A re-tuned system is taken in place, as the reference re-unpacks an
    /// existing source: the particles out keep flying and the emitter keeps
    /// its timing, unless a source with a finite life had that life changed.
    #[test]
    fn a_retuned_system_keeps_the_stream_unless_its_life_changed() {
        use super::{Cloud, EmitInto, Emitter, retune};
        use bevy::math::{Quat, Vec3};
        use bevy::prelude::{Entity, Handle};

        let mut cloud = Cloud {
            emitter: Emitter::new(0),
            particles: Vec::new(),
            entity: Entity::PLACEHOLDER,
            system: live_system(),
            shown: None,
            texture: Handle::default(),
            texture_applied: true,
            visible: true,
            is_hud: false,
            history: CloudHistory::default(),
        };
        let mut total = 0;
        let system = live_system();
        cloud.emitter.emit(
            &system,
            0.5,
            Vec3::ZERO,
            Quat::IDENTITY,
            EmitInto {
                particles: &mut cloud.particles,
                total: &mut total,
                cap: MAX_PARTICLES,
            },
        );
        let out = cloud.particles.len();
        assert!(out > 0, "the stream emitted");

        // The same stream under another CRC, as an update may carry it.
        let mut recrc = live_system();
        recrc.crc = 0x1234;
        retune(&mut cloud, &recrc);
        assert_eq!(cloud.particles.len(), out, "the particles out keep flying");
        assert_eq!(cloud.history.restarts, 0);
        assert!(cloud.texture_applied, "the same sprite is kept");
        assert_eq!(cloud.system, recrc);

        // A source that lives forever keeps its timing whatever its start age.
        let mut aged = recrc.clone();
        aged.start_age = 1.0;
        retune(&mut cloud, &aged);
        assert_eq!(cloud.history.restarts, 0);

        // A finite life set anew starts the source over.
        let mut finite = aged.clone();
        finite.max_age = 5.0;
        retune(&mut cloud, &finite);
        assert_eq!(cloud.history.restarts, 1);
        assert_eq!(
            cloud.particles.len(),
            out,
            "a new life keeps the particles out"
        );
    }

    /// `@setcam_textures` draws every in-world particle with its texture, the
    /// default blob included, but leaves a HUD's particles their own; with no
    /// forced texture a source keeps its own sprite.
    #[test]
    fn the_forced_texture_replaces_every_in_world_sprite() {
        use super::shown_sprite;
        use sl_client_bevy::{TextureKey, Uuid};

        let own = Some(TextureKey::from(Uuid::from_u128(7)));
        let forced = Some(TextureKey::from(Uuid::from_u128(9)));
        assert_eq!(shown_sprite(own, None, false), own);
        assert_eq!(shown_sprite(None, None, false), None);
        assert_eq!(shown_sprite(own, forced, false), forced);
        assert_eq!(shown_sprite(None, forced, false), forced);
        assert_eq!(shown_sprite(own, forced, true), own);
        assert_eq!(shown_sprite(None, forced, true), None);
    }

    /// The probe's reader lists each simulated source's cloud with its render
    /// entity, live count, visibility and history.
    #[test]
    fn live_clouds_lists_each_sources_cloud() {
        use super::{Cloud, Emitter, LiveCloud, live_clouds};
        use bevy::prelude::World;

        let mut world = World::new();
        let render = world.spawn_empty().id();
        let history = CloudHistory {
            shown_frames: 42,
            emptied: 0,
            restarts: 0,
        };
        let source = world
            .spawn((
                ObjectParticleSystem {
                    system: live_system(),
                },
                Cloud {
                    emitter: Emitter::new(0),
                    particles: Vec::new(),
                    entity: render,
                    system: live_system(),
                    shown: None,
                    texture: bevy::prelude::Handle::default(),
                    texture_applied: false,
                    visible: true,
                    is_hud: false,
                    history,
                },
            ))
            .id();
        // An object that is no particle source is not listed.
        let _prim = world.spawn_empty();
        assert_eq!(
            live_clouds(&mut world),
            vec![LiveCloud {
                source,
                render,
                live: 0,
                shown: true,
                history,
            }]
        );
    }
}
