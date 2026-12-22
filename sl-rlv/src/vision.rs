//! The **vision** family: what `@setsphere` and `@setoverlay` do to what the
//! user sees.
//!
//! Both are RLVa 2.2+ *effects*: an object that holds the restriction owns one
//! effect, configures it through its own knobs
//! ([`RlvLocalModifier`]s such as `@setsphere_mode:1=force`), and the viewer
//! draws it every frame until the object lets go.
//!
//! - **`@setsphere`** is a post-process over the finished world frame. Each
//!   pixel's distance from a centre (the avatar or the camera) decides how
//!   strongly the effect applies there, ramping from `valuemin` at `distmin` to
//!   `valuemax` at `distmax`; the effect is a blend towards a colour, a blur, a
//!   chromatic aberration or a pixelation. Up to six objects may hold it, and
//!   their effects run one after the other, each over the previous one's
//!   output.
//! - **`@setoverlay`** lays a texture over the whole world view, under the HUD
//!   attachments and the interface. Only one linkset's overlays show at a time;
//!   with `@setoverlay_touch` held, a click on an opaque part of the overlay
//!   reaches nothing in the world.
//!
//! The values animate: a sphere knob written while its `tween` knob is set, and
//! an overlay's alpha and tint under `@setoverlay_tween=force`, move from where
//! they are to the new value over that many seconds rather than jumping
//! ([`RlvTween`]).
//!
//! [`RlvVision`] is the effect list, kept by the consumer and brought up to
//! date with [`RlvVision::sync`] after every change to the restrictions; it
//! replays the knob writes the state recorded ([`RlvState::local_modifier_writes`])
//! in the order they were made, so it lands where the reference's handlers,
//! which see each write as it arrives, land. [`RlvVision::spheres`] and
//! [`RlvVision::overlays`] then answer what to draw at a moment in time. None
//! of it draws anything.
//!
//! Reference (Firestorm, read-only): `rlveffects.cpp` (`RlvOverlayEffect`,
//! `RlvSphereEffect`), `rlvF.glsl` (the sphere shader), `llvisualeffect.cpp`
//! (`LLTweenableValueLerp`, `LLVfxManager`'s ordering), `rlvhandler.cpp`
//! (`@setoverlay`, `@setoverlay_touch`, `@setsphere`, `@setoverlay_tween`),
//! `llviewerwindow.cpp` (`LLPickInfo::fetchResults`' overlay test).

use uuid::Uuid;

use crate::behaviour::{RlvBehaviour, RlvLocalModifier};
use crate::modifier::RlvModifierValue;
use crate::state::{RlvModifierWrite, RlvState};

/// The sphere's default effect parameters (`c_SphereDefaultColor`): black, at
/// zero for every other mode's parameters.
const SPHERE_DEFAULT_PARAMS: [f32; 4] = [0.0; 4];
/// The sphere's default distances, metres (`c_SphereDefaultDistance`).
const SPHERE_DEFAULT_DISTANCE: f32 = 0.0;
/// The sphere's default `distextend` (`c_SphereDefaultDistanceExtend`).
const SPHERE_DEFAULT_DIST_EXTEND: i32 = 1;
/// The sphere's default strength at both ends (`c_SphereDefaultAlpha`).
const SPHERE_DEFAULT_VALUE: f32 = 1.0;
/// The overlay's default alpha (`c_DefaultAlpha`).
const OVERLAY_DEFAULT_ALPHA: f32 = 1.0;
/// The overlay's default tint (`c_DefaultColor`): untinted.
const OVERLAY_DEFAULT_TINT: [f32; 3] = [1.0; 3];
/// The link-number base an active overlay's priority counts down from
/// (`256 - Rlv::getObjectLinkNumber`).
const OVERLAY_PRIORITY_BASE: i32 = 256;

/// A value an effect can animate: anything that interpolates linearly.
pub trait RlvLerp: Copy {
    /// The value `t` of the way from `from` to `to` (`lerp`).
    #[must_use]
    fn lerp(from: Self, to: Self, t: f32) -> Self;
}

impl RlvLerp for f32 {
    fn lerp(from: Self, to: Self, t: f32) -> Self {
        (to - from).mul_add(t, from)
    }
}

impl<const N: usize> RlvLerp for [f32; N] {
    fn lerp(from: Self, to: Self, t: f32) -> Self {
        let mut out = from;
        for (slot, (start, end)) in out.iter_mut().zip(from.into_iter().zip(to)) {
            *slot = f32::lerp(start, end, t);
        }
        out
    }
}

/// One animated effect value (`LLTweenableValueLerp`): either settled, or on
/// its way from where it was to a new value over a stretch of time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvTween<T> {
    /// Where the animation started.
    from: T,
    /// Where it ends, and where it rests once it has.
    to: T,
    /// When it started, seconds on the consumer's clock.
    start: f64,
    /// How long it takes, seconds. Zero for a value that is simply set.
    duration: f64,
}

impl<T: RlvLerp> RlvTween<T> {
    /// A value at rest at `value`.
    #[must_use]
    pub const fn settled(value: T) -> Self {
        Self {
            from: value,
            to: value,
            start: 0.0,
            duration: 0.0,
        }
    }

    /// The value at `now`. Past the end of the animation — or at any time for
    /// a settled value — that is where it ends.
    #[must_use]
    pub fn get(&self, now: f64) -> T {
        // The reference divides without guarding: a zero or negative duration
        // and a clock that has not moved give no factor below one, so the
        // value lands at once. That is the comparison as written.
        let factor = (now - self.start) / self.duration;
        if factor < 1.0 {
            T::lerp(self.from, self.to, factor_to_f32(factor))
        } else {
            self.to
        }
    }

    /// Jump to `value` (`LLTweenableValue::operator=`), dropping any animation
    /// under way.
    pub const fn set(&mut self, value: T) {
        *self = Self::settled(value);
    }

    /// Animate from wherever the value is at `now` to `value` over `duration`
    /// seconds (`LLTweenableValueLerp::start`).
    pub fn start(&mut self, value: T, duration: f32, now: f64) {
        self.from = self.get(now);
        self.to = value;
        self.start = now;
        self.duration = f64::from(duration);
    }

    /// Whether the value is still moving at `now`.
    #[must_use]
    pub fn is_moving(&self, now: f64) -> bool {
        (now - self.start) / self.duration < 1.0
    }
}

/// Narrow an animation factor to the precision the values it mixes are kept at.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "an animation factor below one; f32 is the precision it mixes at"
)]
const fn factor_to_f32(factor: f64) -> f32 {
    factor as f32
}

/// What a sphere does to the pixels it reaches (`ESphereMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RlvSphereMode {
    /// Mix towards a colour (`color`), by the strength.
    Blend,
    /// A fixed 13-tap Gaussian, its taps spread by the strength in pixels.
    Blur,
    /// A Gaussian of `param.x` taps whose spread (sigma) is the strength.
    BlurVariable,
    /// Shift red by `param.xy` and blue by `param.zw` pixels, mixed in by the
    /// strength.
    ChromaticAberration,
    /// Blocks of `param.x` by `param.y` pixels wherever the strength is
    /// positive.
    Pixelate,
}

impl RlvSphereMode {
    /// The mode `@setsphere_mode:<n>` names. Any other number is a mode the
    /// reference draws nothing for: its run switch falls through to the end.
    #[must_use]
    pub const fn from_int(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Blend),
            1 => Some(Self::Blur),
            2 => Some(Self::BlurVariable),
            3 => Some(Self::ChromaticAberration),
            4 => Some(Self::Pixelate),
            _ => None,
        }
    }

    /// The number the sphere shader switches on (`rlvEffectMode`).
    #[must_use]
    pub const fn shader_index(self) -> u32 {
        match self {
            Self::Blend => 0,
            Self::Blur => 1,
            Self::BlurVariable => 2,
            Self::ChromaticAberration => 3,
            Self::Pixelate => 4,
        }
    }

    /// Whether the mode is a blur, which the reference draws as two passes —
    /// one along each screen axis.
    #[must_use]
    pub const fn is_blur(self) -> bool {
        matches!(self, Self::Blur | Self::BlurVariable)
    }
}

/// Where a sphere's distances are measured from (`ESphereOrigin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RlvSphereOrigin {
    /// The own avatar's render position — the default, and what any number
    /// but `1` means.
    Avatar,
    /// The camera.
    Camera,
}

impl RlvSphereOrigin {
    /// The origin `@setsphere_origin:<n>` names.
    #[must_use]
    pub const fn from_int(value: i32) -> Self {
        if value == 1 {
            Self::Camera
        } else {
            Self::Avatar
        }
    }
}

/// One sphere as it is to be drawn at a moment: every animated value resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvSphereFrame {
    /// What it does to the pixels it reaches.
    pub mode: RlvSphereMode,
    /// Where its distances are measured from.
    pub origin: RlvSphereOrigin,
    /// The mode's parameters: the colour for a blend (`color` writes `r/g/b`
    /// and `1`), the kernel, drift or block size for the others (`param`).
    pub params: [f32; 4],
    /// Where the ramp starts, metres.
    pub dist_min: f32,
    /// Where the ramp ends, metres; never less than [`Self::dist_min`].
    pub dist_max: f32,
    /// The strength at [`Self::dist_min`].
    pub value_min: f32,
    /// The strength at [`Self::dist_max`].
    pub value_max: f32,
    /// Whether a pixel closer than [`Self::dist_min`] keeps
    /// [`Self::value_min`] rather than going untouched.
    pub keep_below_min: bool,
    /// Whether a pixel farther than [`Self::dist_max`] keeps
    /// [`Self::value_max`] rather than going untouched.
    pub keep_beyond_max: bool,
}

impl RlvSphereFrame {
    /// How strongly the sphere applies to a pixel `distance` metres from its
    /// origin — the sphere shader's ramp (`rlvF.glsl`), computed the same way
    /// so a test can say what a pixel will get.
    ///
    /// Between the two distances the strength runs linearly from
    /// `value_min` to `value_max` (and on past them, as the formula does, for
    /// a distance the two clauses below do not catch). Below `dist_min` it is
    /// `value_min` if [`Self::keep_below_min`] and nothing otherwise; beyond
    /// `dist_max`, `value_max` if [`Self::keep_beyond_max`].
    #[must_use]
    pub fn strength(&self, distance: f32) -> f32 {
        let ramp = (distance - self.dist_min) / (self.dist_max - self.dist_min);
        let mut strength = (self.value_max - self.value_min).mul_add(ramp, self.value_min);
        if distance < self.dist_min {
            strength = if self.keep_below_min {
                self.value_min
            } else {
                0.0
            };
        }
        if distance > self.dist_max {
            strength = if self.keep_beyond_max {
                self.value_max
            } else {
                0.0
            };
        }
        strength
    }
}

/// One object's sphere effect (`RlvSphereEffect`).
#[derive(Debug, Clone, PartialEq)]
struct SphereEffect {
    /// The object that holds `@setsphere`.
    object: Uuid,
    /// When it took it ([`RlvState::effect_since`]): a different number is a
    /// new effect.
    since: u64,
    /// The last knob write already applied.
    seen: u64,
    /// `mode`, as written.
    mode: i32,
    /// `origin`, as written.
    origin: i32,
    /// `color` and `param`, which share one value.
    params: RlvTween<[f32; 4]>,
    /// `distmin`.
    dist_min: RlvTween<f32>,
    /// `distmax`.
    dist_max: RlvTween<f32>,
    /// `distextend`, as written.
    dist_extend: i32,
    /// `valuemin`.
    value_min: RlvTween<f32>,
    /// `valuemax`.
    value_max: RlvTween<f32>,
    /// `tween`: seconds a later write animates over, zero to jump.
    tween: f32,
}

impl SphereEffect {
    /// A sphere at the reference's defaults.
    const fn new(object: Uuid, since: u64) -> Self {
        Self {
            object,
            since,
            seen: since,
            mode: 0,
            origin: 0,
            params: RlvTween::settled(SPHERE_DEFAULT_PARAMS),
            dist_min: RlvTween::settled(SPHERE_DEFAULT_DISTANCE),
            dist_max: RlvTween::settled(SPHERE_DEFAULT_DISTANCE),
            dist_extend: SPHERE_DEFAULT_DIST_EXTEND,
            value_min: RlvTween::settled(SPHERE_DEFAULT_VALUE),
            value_max: RlvTween::settled(SPHERE_DEFAULT_VALUE),
            tween: 0.0,
        }
    }

    /// Set or animate one of the animated values, as the knob's handler does:
    /// jump while `tween` is zero, animate otherwise.
    fn write<T: RlvLerp>(target: &mut RlvTween<T>, value: T, tween: f32, now: f64) {
        if tween == 0.0 {
            target.set(value);
        } else {
            target.start(value, tween, now);
        }
    }

    /// Apply one knob write (`RlvSphereEffect::on*Changed`). A value of the
    /// wrong type cannot reach here — the state refuses it — so one is treated
    /// as a clear.
    fn apply(&mut self, modifier: RlvLocalModifier, write: RlvModifierWrite, now: f64) {
        let value = write.value;
        let tween = self.tween;
        match modifier {
            RlvLocalModifier::SphereMode => {
                self.mode = value.and_then(RlvModifierValue::as_int).unwrap_or(0);
            }
            RlvLocalModifier::SphereOrigin => {
                self.origin = value.and_then(RlvModifierValue::as_int).unwrap_or(0);
            }
            RlvLocalModifier::SphereColor => {
                let params = value
                    .and_then(RlvModifierValue::as_vector3)
                    .map_or(SPHERE_DEFAULT_PARAMS, |[red, green, blue]| {
                        [red, green, blue, 1.0]
                    });
                Self::write(&mut self.params, params, tween, now);
            }
            RlvLocalModifier::SphereParams => {
                let params = value
                    .and_then(RlvModifierValue::as_vector4)
                    .unwrap_or(SPHERE_DEFAULT_PARAMS);
                Self::write(&mut self.params, params, tween, now);
            }
            RlvLocalModifier::SphereDistmin => {
                let distance = value
                    .and_then(RlvModifierValue::as_float)
                    .unwrap_or(SPHERE_DEFAULT_DISTANCE);
                Self::write(&mut self.dist_min, distance, tween, now);
            }
            RlvLocalModifier::SphereDistmax => {
                let distance = value
                    .and_then(RlvModifierValue::as_float)
                    .unwrap_or(SPHERE_DEFAULT_DISTANCE);
                Self::write(&mut self.dist_max, distance, tween, now);
            }
            RlvLocalModifier::SphereDistextend => {
                self.dist_extend = value
                    .and_then(RlvModifierValue::as_int)
                    .unwrap_or(SPHERE_DEFAULT_DIST_EXTEND);
            }
            RlvLocalModifier::SphereValuemin => {
                let strength = value
                    .and_then(RlvModifierValue::as_float)
                    .unwrap_or(SPHERE_DEFAULT_VALUE);
                Self::write(&mut self.value_min, strength, tween, now);
            }
            RlvLocalModifier::SphereValuemax => {
                let strength = value
                    .and_then(RlvModifierValue::as_float)
                    .unwrap_or(SPHERE_DEFAULT_VALUE);
                Self::write(&mut self.value_max, strength, tween, now);
            }
            RlvLocalModifier::SphereTween => {
                self.tween = value.and_then(RlvModifierValue::as_float).unwrap_or(0.0);
            }
            _ => {}
        }
    }

    /// The sphere at `now`, or `None` for a mode the reference draws nothing
    /// for.
    fn frame(&self, now: f64) -> Option<RlvSphereFrame> {
        let mode = RlvSphereMode::from_int(self.mode)?;
        let dist_min = self.dist_min.get(now);
        let dist_max = self.dist_max.get(now);
        Some(RlvSphereFrame {
            mode,
            origin: RlvSphereOrigin::from_int(self.origin),
            params: self.params.get(now),
            dist_min,
            dist_max: if dist_max >= dist_min {
                dist_max
            } else {
                dist_min
            },
            value_min: self.value_min.get(now),
            value_max: self.value_max.get(now),
            // `ESphereDistExtend`: bit 1 (`Max`) extends the maximum value
            // beyond the maximum distance, bit 2 (`Min`) the minimum below
            // the minimum (`setShaderUniforms` passes `Min` as
            // `rlvEffectParam3.x`, which `rlvF.glsl` tests below `distmin`).
            keep_below_min: self.dist_extend & 2 != 0,
            keep_beyond_max: self.dist_extend & 1 != 0,
        })
    }

    /// Whether any animated value is still moving at `now`.
    fn is_moving(&self, now: f64) -> bool {
        self.params.is_moving(now)
            || self.dist_min.is_moving(now)
            || self.dist_max.is_moving(now)
            || self.value_min.is_moving(now)
            || self.value_max.is_moving(now)
    }
}

/// One overlay as it is to be drawn at a moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvOverlayFrame {
    /// The object whose overlay it is.
    pub object: Uuid,
    /// The texture laid over the world view.
    pub texture: Uuid,
    /// The colour the texture is multiplied by.
    pub tint: [f32; 3],
    /// The opacity it is drawn with on top of the texture's own, `0..=1`.
    pub alpha: f32,
    /// Whether a click on an opaque part of it reaches nothing in the world
    /// (`@setoverlay_touch`).
    pub blocks_touch: bool,
}

/// One object's overlay effect (`RlvOverlayEffect`).
#[derive(Debug, Clone, PartialEq)]
struct OverlayEffect {
    /// The object that holds `@setoverlay`.
    object: Uuid,
    /// When it took it: a different number is a new effect.
    since: u64,
    /// The last knob write already applied.
    seen: u64,
    /// `alpha`.
    alpha: RlvTween<f32>,
    /// `tint`.
    tint: RlvTween<[f32; 3]>,
    /// `texture`. No texture, no overlay.
    texture: Option<Uuid>,
    /// Whether this overlay's linkset is the one shown.
    enabled: bool,
    /// Where it draws among the shown ones: higher first, so a linkset's root
    /// is under its children.
    priority: i32,
}

impl OverlayEffect {
    /// An overlay at the reference's defaults: not shown until the selection
    /// pass picks its linkset.
    const fn new(object: Uuid, since: u64) -> Self {
        Self {
            object,
            since,
            seen: since,
            alpha: RlvTween::settled(OVERLAY_DEFAULT_ALPHA),
            tint: RlvTween::settled(OVERLAY_DEFAULT_TINT),
            texture: None,
            enabled: false,
            priority: 0,
        }
    }

    /// Apply one knob write (`RlvOverlayEffect::on*ValueChanged`, and
    /// `tweenAlpha` / `tweenColor` for a write `@setoverlay_tween` made).
    fn apply(&mut self, modifier: RlvLocalModifier, write: RlvModifierWrite, now: f64) {
        match modifier {
            RlvLocalModifier::OverlayAlpha => {
                let alpha = write
                    .value
                    .and_then(RlvModifierValue::as_float)
                    .unwrap_or(OVERLAY_DEFAULT_ALPHA);
                match write.tween {
                    Some(duration) => self.alpha.start(alpha, duration, now),
                    None => self.alpha.set(alpha),
                }
            }
            RlvLocalModifier::OverlayTint => {
                let tint = write
                    .value
                    .and_then(RlvModifierValue::as_vector3)
                    .unwrap_or(OVERLAY_DEFAULT_TINT);
                match write.tween {
                    Some(duration) => self.tint.start(tint, duration, now),
                    None => self.tint.set(tint),
                }
            }
            RlvLocalModifier::OverlayTexture => {
                self.texture = write.value.and_then(RlvModifierValue::as_uuid);
            }
            _ => {}
        }
    }
}

/// Where an object sits in its linkset, as the overlay selection needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RlvLinkPosition {
    /// The linkset's root (the object itself for a single prim or an object
    /// the viewer does not know).
    pub root: Uuid,
    /// Its link number (`Rlv::getObjectLinkNumber`): `1` for the root of a
    /// linkset, `2` and up for a child, `0` for a single prim or an unknown
    /// object.
    pub link_number: u32,
}

impl RlvLinkPosition {
    /// An object the viewer knows nothing about, or one with no linkset.
    #[must_use]
    pub const fn alone(object: Uuid) -> Self {
        Self {
            root: object,
            link_number: 0,
        }
    }
}

/// The vision effects in force, kept by the consumer between frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RlvVision {
    /// The spheres, in the order their objects took `@setsphere` — the order
    /// they run in.
    spheres: Vec<SphereEffect>,
    /// The overlays, in the order their objects took `@setoverlay`.
    overlays: Vec<OverlayEffect>,
    /// Which overlays have `@setoverlay_touch` held, by object.
    touch_blockers: Vec<Uuid>,
}

impl RlvVision {
    /// No effects.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Bring the effects up to date with `state` at `now` (seconds on the
    /// consumer's clock, the same clock [`Self::spheres`] and
    /// [`Self::overlays`] are asked with): an object that took the restriction
    /// gains an effect at the defaults, one that let go loses it, and every
    /// knob write since the last look is applied in the order it was made.
    ///
    /// `link` places an object in its linkset, which decides whose overlays
    /// show (see [`Self::overlays`]). Call this after every change to the
    /// restrictions; between changes the effects only animate.
    pub fn sync(
        &mut self,
        state: &RlvState,
        now: f64,
        mut link: impl FnMut(Uuid) -> RlvLinkPosition,
    ) {
        sync_effects(&mut self.spheres, state, now);
        sync_effects(&mut self.overlays, state, now);
        self.touch_blockers = self
            .overlays
            .iter()
            .map(|effect| effect.object)
            .filter(|&object| state.has_behaviour_from(object, RlvBehaviour::SetoverlayTouch, ""))
            .collect();
        self.select_overlay_linkset(&mut link);
    }

    /// Show the overlays of one linkset only (`@setoverlay`'s handler, "refresh
    /// overlay effects according to object hierarchy"): the linkset already
    /// shown keeps showing while any of its overlays remains; otherwise the
    /// first overlay in draw order picks it. A shown overlay draws in link
    /// order, the root first and every child over it.
    ///
    /// The reference breaks a tie in draw order by where each effect happens
    /// to sit in memory; this breaks it by the order the objects took
    /// `@setoverlay`, which is the same in every run.
    fn select_overlay_linkset(&mut self, link: &mut impl FnMut(Uuid) -> RlvLinkPosition) {
        self.sort_overlays();
        let Some(anchor) = self
            .overlays
            .iter()
            .find(|effect| effect.enabled)
            .or_else(|| self.overlays.first())
        else {
            return;
        };
        let active_root = link(anchor.object).root;
        for effect in &mut self.overlays {
            let position = link(effect.object);
            effect.enabled = position.root == active_root;
            if effect.enabled {
                effect.priority = OVERLAY_PRIORITY_BASE
                    .saturating_sub(i32::try_from(position.link_number).unwrap_or(i32::MAX));
            }
        }
        self.sort_overlays();
    }

    /// Order the overlays as the reference's effect list is: higher priority
    /// first, then by when the effect began.
    fn sort_overlays(&mut self) {
        self.overlays.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then(left.since.cmp(&right.since))
        });
    }

    /// The spheres to draw at `now`, in the order they run, each over the
    /// previous one's output. A sphere whose mode is not one the reference
    /// knows draws nothing and is left out.
    #[must_use]
    pub fn spheres(&self, now: f64) -> Vec<RlvSphereFrame> {
        self.spheres
            .iter()
            .filter_map(|effect| effect.frame(now))
            .collect()
    }

    /// The overlays to draw at `now`, bottom first. Only the shown linkset's
    /// overlays are listed, and only those with a texture: one without draws
    /// nothing and blocks nothing.
    #[must_use]
    pub fn overlays(&self, now: f64) -> Vec<RlvOverlayFrame> {
        self.overlays
            .iter()
            .filter(|effect| effect.enabled)
            .filter_map(|effect| {
                Some(RlvOverlayFrame {
                    object: effect.object,
                    texture: effect.texture?,
                    tint: effect.tint.get(now),
                    alpha: effect.alpha.get(now).clamp(0.0, 1.0),
                    blocks_touch: self.touch_blockers.contains(&effect.object),
                })
            })
            .collect()
    }

    /// Whether any effect is in force at all — a sphere, or an overlay that
    /// draws.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.spheres.is_empty()
            && self
                .overlays
                .iter()
                .all(|effect| !effect.enabled || effect.texture.is_none())
    }

    /// Whether anything is still animating at `now`.
    #[must_use]
    pub fn is_moving(&self, now: f64) -> bool {
        self.spheres.iter().any(|effect| effect.is_moving(now))
            || self
                .overlays
                .iter()
                .any(|effect| effect.alpha.is_moving(now) || effect.tint.is_moving(now))
    }
}

/// Bring one family's effect list up to date: drop the effects whose object
/// let go (or let go and took it again), add one at the defaults for each new
/// holder, and replay every write each effect has not yet seen.
fn sync_effects<E: Effect>(effects: &mut Vec<E>, state: &RlvState, now: f64) {
    let behaviour = E::BEHAVIOUR;
    let holders: Vec<(Uuid, u64)> = state
        .objects_holding(behaviour)
        .filter_map(|object| Some((object, state.effect_since(object, behaviour)?)))
        .collect();
    effects.retain(|effect| holders.contains(&(effect.object(), effect.since())));
    for &(object, since) in &holders {
        if !effects
            .iter()
            .any(|effect| effect.object() == object && effect.since() == since)
        {
            effects.push(E::new(object, since));
        }
    }
    for effect in effects.iter_mut() {
        let last_seen = *effect.seen_mut();
        for (modifier, write) in state.local_modifier_writes(effect.object()) {
            if modifier.behaviour() == behaviour && write.seq > last_seen {
                *effect.seen_mut() = write.seq;
                effect.apply(modifier, write, now);
            }
        }
    }
    // Run in the order the objects took the restriction, as the effect list's
    // ties do in practice.
    effects.sort_by_key(Effect::since);
}

/// What [`sync_effects`] needs of an effect.
trait Effect {
    /// The restriction that owns this kind of effect.
    const BEHAVIOUR: RlvBehaviour;
    /// A fresh effect for `object`, which took the restriction at `since`.
    fn new(object: Uuid, since: u64) -> Self;
    /// The object it belongs to.
    fn object(&self) -> Uuid;
    /// When the object took the restriction.
    fn since(&self) -> u64;
    /// The last knob write applied.
    fn seen_mut(&mut self) -> &mut u64;
    /// Apply one knob write.
    fn apply(&mut self, modifier: RlvLocalModifier, write: RlvModifierWrite, now: f64);
}

impl Effect for SphereEffect {
    const BEHAVIOUR: RlvBehaviour = RlvBehaviour::Setsphere;

    fn new(object: Uuid, since: u64) -> Self {
        Self::new(object, since)
    }

    fn object(&self) -> Uuid {
        self.object
    }

    fn since(&self) -> u64 {
        self.since
    }

    fn seen_mut(&mut self) -> &mut u64 {
        &mut self.seen
    }

    fn apply(&mut self, modifier: RlvLocalModifier, write: RlvModifierWrite, now: f64) {
        Self::apply(self, modifier, write, now);
    }
}

impl Effect for OverlayEffect {
    const BEHAVIOUR: RlvBehaviour = RlvBehaviour::Setoverlay;

    fn new(object: Uuid, since: u64) -> Self {
        Self::new(object, since)
    }

    fn object(&self) -> Uuid {
        self.object
    }

    fn since(&self) -> u64 {
        self.since
    }

    fn seen_mut(&mut self) -> &mut u64 {
        &mut self.seen
    }

    fn apply(&mut self, modifier: RlvLocalModifier, write: RlvModifierWrite, now: f64) {
        Self::apply(self, modifier, write, now);
    }
}

#[cfg(test)]
mod tests;
