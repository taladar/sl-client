//! The **camera** family: what `@setcam_*` lets the user do with the view, the
//! RLV camera view its offsets switch to, and what its `=force` commands ask.
//!
//! Three layers, like the rest of the crate, none of which moves a camera:
//!
//! - [`RlvCameraRules`] is the camera section of the reference's `RlvActions`
//!   façade (`rlvactions.cpp`, "Camera"): may the field of view or the camera
//!   preset change, may the camera go into mouselook, and what the distance
//!   and field-of-view limits are. It needs nothing about the world, so it
//!   hangs off [`RlvState::camera`] rather than [`RlvActions`](crate::RlvActions);
//! - [`RlvCameraView`] is the reference's `CAMERA_RLV_SETCAM_VIEW` preset and
//!   its three controls (`CameraOffsetRLVaView`, `CameraOffsetScaleRLVa`,
//!   `FocusOffsetRLVaView`). Holding `@setcam`, `@setcam_eyeoffset`,
//!   `@setcam_eyeoffsetscale` or `@setcam_focusoffset` switches the camera to
//!   it; the modifiers and the `=force` forms write its controls. It keeps what
//!   it last saw of the state, so a consumer re-syncs it after every change and
//!   it works out the toggles the reference's handlers fire on;
//! - [`RlvCameraForce`] reads the family's `=force` commands — `@setcam_focus`,
//!   `@setcam_fov`, `@setcam_mode` and the three offsets — with the reference's
//!   option grammar and failures.
//!
//! Angles are radians and distances metres throughout, as in the reference.
//!
//! Reference (Firestorm, read-only): `rlvactions.cpp` (the façade),
//! `rlvhandler.cpp` (`setCameraOverride`, the `@setcam*` toggle and value
//! handlers, `RlvForceCamEyeFocusOffsetHandler` and the `SETCAM_FOCUS`,
//! `SETCAM_FOV` and `SETCAM_MODE` force handlers), `llagentcamera.cpp`
//! (`switchCameraPreset`, `getCameraOffsetInitial`, `getFocusOffsetInitial`,
//! `getCameraOffsetScale`).

use uuid::Uuid;

use crate::behaviour::RlvBehaviour;
use crate::command::RlvCommand;
use crate::extension::parse_prefix;
use crate::force::{parse_uuid, parse_vector};
use crate::modifier::{DEFAULT_FIELD_OF_VIEW, RlvModifier};
use crate::state::{RlvOutcome, RlvState};

/// The camera behaviours that lock the camera preset to the RLV view
/// (`RlvActions::isCameraPresetLocked`).
const PRESET_LOCKS: [RlvBehaviour; 4] = [
    RlvBehaviour::Setcam,
    RlvBehaviour::SetcamEyeoffset,
    RlvBehaviour::SetcamEyeoffsetscale,
    RlvBehaviour::SetcamFocusoffset,
];

/// The three behaviours whose toggles switch the RLV view on and, once none
/// of their modifiers has a value left, off again
/// (`RlvBehaviourCamEyeFocusOffsetHandler`).
const OFFSET_LOCKS: [RlvBehaviour; 3] = [
    RlvBehaviour::SetcamEyeoffset,
    RlvBehaviour::SetcamEyeoffsetscale,
    RlvBehaviour::SetcamFocusoffset,
];

/// A distance range the camera is held in, metres: no closer than `min` and
/// no farther than `max` (`f32::MAX` when only a minimum is set, `0` when only
/// a maximum is).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvDistanceRange {
    /// The least distance.
    pub min: f32,
    /// The greatest distance.
    pub max: f32,
}

impl RlvDistanceRange {
    /// Whether the range pins one distance (`min == max`), which the reference
    /// calls a *locked* avatar distance.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.min.total_cmp(&self.max).is_eq()
    }
}

/// The field-of-view bounds in force, radians. A side nothing limits is
/// `None`: the caller fills it with the lens's own limit, as the reference
/// fills it with `getMinView` / `getMaxView`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvFovRange {
    /// The narrowest field of view allowed.
    pub min: Option<f32>,
    /// The widest field of view allowed.
    pub max: Option<f32>,
}

impl RlvFovRange {
    /// `fov` held inside these bounds. A minimum above the maximum lets the
    /// maximum win, as `llclamp` does.
    #[must_use]
    pub fn clamp(&self, fov: f32) -> f32 {
        let floored = self.min.map_or(fov, |min| fov.max(min));
        self.max.map_or(floored, |max| floored.min(max))
    }
}

/// The camera section of the façade, answered from the restrictions alone.
#[derive(Debug, Clone, Copy)]
pub struct RlvCameraRules<'state> {
    /// The restrictions in force.
    state: &'state RlvState,
}

impl<'state> RlvCameraRules<'state> {
    /// The camera section of the façade over `state`'s restrictions; also
    /// [`RlvState::camera`].
    #[must_use]
    pub const fn new(state: &'state RlvState) -> Self {
        Self { state }
    }

    /// Whether some object holds `behaviour`.
    fn has(&self, behaviour: RlvBehaviour) -> bool {
        self.state.has_behaviour(behaviour)
    }

    /// The float in force on `modifier`.
    fn float(&self, modifier: RlvModifier) -> f32 {
        self.state
            .modifiers()
            .value(modifier)
            .as_float()
            .unwrap_or_default()
    }

    /// Whether `object` may change the field of view
    /// (`RlvActions::canChangeCameraFOV`): once an object holds `@setcam`, only
    /// that object may.
    #[must_use]
    pub fn can_change_fov(&self, object: Uuid) -> bool {
        !self.has(RlvBehaviour::Setcam)
            || self
                .state
                .has_behaviour_from(object, RlvBehaviour::Setcam, "")
    }

    /// Whether `object` may change the camera preset — the offsets
    /// (`RlvActions::canChangeCameraPreset`): only the `@setcam` holder, if
    /// there is one, and nobody while an offset is pinned by `=n`.
    #[must_use]
    pub fn can_change_preset(&self, object: Uuid) -> bool {
        self.can_change_fov(object) && OFFSET_LOCKS.iter().all(|&lock| !self.has(lock))
    }

    /// Whether the camera may go into mouselook
    /// (`RlvActions::canChangeToMouselook`): not while `@setcam_mouselook` is
    /// held — only the `@setcam` holder's counts once there is one — and not
    /// while a minimum avatar distance other than zero is set.
    #[must_use]
    pub fn can_change_to_mouselook(&self) -> bool {
        let blocked = if self.has(RlvBehaviour::Setcam) {
            self.state
                .modifiers()
                .primary_object(RlvModifier::SetcamAvdistmin)
                .is_some_and(|holder| {
                    self.state
                        .has_behaviour_from(holder, RlvBehaviour::SetcamMouselook, "")
                })
        } else {
            self.has(RlvBehaviour::SetcamMouselook)
        };
        let modifiers = self.state.modifiers();
        // `getValue<float>() == 0.f` lets mouselook through; anything else,
        // NaN included, does not.
        let min = self.float(RlvModifier::SetcamAvdistmin);
        let has_min =
            modifiers.has_value(RlvModifier::SetcamAvdistmin) && (min.abs() > 0.0 || min.is_nan());
        !blocked && !has_min
    }

    /// Whether any camera distance is limited
    /// (`RlvActions::isCameraDistanceClamped`).
    #[must_use]
    pub fn is_distance_clamped(&self) -> bool {
        [
            RlvBehaviour::SetcamAvdistmin,
            RlvBehaviour::SetcamAvdistmax,
            RlvBehaviour::SetcamOrigindistmin,
            RlvBehaviour::SetcamOrigindistmax,
        ]
        .into_iter()
        .any(|behaviour| self.has(behaviour))
    }

    /// Whether the field of view is limited (`RlvActions::isCameraFOVClamped`).
    #[must_use]
    pub fn is_fov_clamped(&self) -> bool {
        self.has(RlvBehaviour::SetcamFovmin) || self.has(RlvBehaviour::SetcamFovmax)
    }

    /// Whether the camera is held on the RLV view
    /// (`RlvActions::isCameraPresetLocked`).
    #[must_use]
    pub fn is_preset_locked(&self) -> bool {
        PRESET_LOCKS.iter().any(|&lock| self.has(lock))
    }

    /// Whether the camera's focus is held on the avatar (`@setcam_unlock`).
    #[must_use]
    pub fn is_focus_locked_to_avatar(&self) -> bool {
        self.has(RlvBehaviour::SetcamUnlock)
    }

    /// The range of distances the camera is kept in from the avatar's head,
    /// if one is set (`RlvActions::getCameraAvatarDistanceLimits`).
    #[must_use]
    pub fn avatar_distance_limits(&self) -> Option<RlvDistanceRange> {
        self.distance_limits(
            (RlvBehaviour::SetcamAvdistmin, RlvModifier::SetcamAvdistmin),
            (RlvBehaviour::SetcamAvdistmax, RlvModifier::SetcamAvdistmax),
        )
    }

    /// The range of distances the camera is kept in from where the view would
    /// put it with the focus on the avatar, if one is set
    /// (`RlvActions::getCameraOriginDistanceLimits`).
    #[must_use]
    pub fn origin_distance_limits(&self) -> Option<RlvDistanceRange> {
        self.distance_limits(
            (
                RlvBehaviour::SetcamOrigindistmin,
                RlvModifier::SetcamOrigindistmin,
            ),
            (
                RlvBehaviour::SetcamOrigindistmax,
                RlvModifier::SetcamOrigindistmax,
            ),
        )
    }

    /// One distance range: a side counts once its behaviour is held, at the
    /// modifier's value in force.
    fn distance_limits(
        &self,
        (min_behaviour, min_modifier): (RlvBehaviour, RlvModifier),
        (max_behaviour, max_modifier): (RlvBehaviour, RlvModifier),
    ) -> Option<RlvDistanceRange> {
        let has_min = self.has(min_behaviour);
        let has_max = self.has(max_behaviour);
        (has_min || has_max).then(|| RlvDistanceRange {
            min: if has_min {
                self.float(min_modifier)
            } else {
                0.0
            },
            max: if has_max {
                self.float(max_modifier)
            } else {
                f32::MAX
            },
        })
    }

    /// The field-of-view bounds, if any are set
    /// (`RlvActions::getCameraFOVLimits`).
    #[must_use]
    pub fn fov_limits(&self) -> Option<RlvFovRange> {
        let has_min = self.has(RlvBehaviour::SetcamFovmin);
        let has_max = self.has(RlvBehaviour::SetcamFovmax);
        (has_min || has_max).then(|| RlvFovRange {
            min: has_min.then(|| self.float(RlvModifier::SetcamFovmin)),
            max: has_max.then(|| self.float(RlvModifier::SetcamFovmax)),
        })
    }

    /// The texture every in-world face is drawn with while `@setcam_textures`
    /// holds, or `None` when nothing forces one.
    ///
    /// The reference switches on the modifier having a value rather than on the
    /// behaviour (`RlvBehaviourModifierHandler<RLV_MODIFIER_SETCAM_TEXTURE>`),
    /// so once an object holds `@setcam` only that object's texture counts, and
    /// none at all when it set none. A bare `@setcam_textures` contributes
    /// `IMG_DEFAULT`, the texture an unresolved asset is drawn with.
    #[must_use]
    pub fn forced_texture(&self) -> Option<Uuid> {
        let modifiers = self.state.modifiers();
        modifiers
            .has_value(RlvModifier::SetcamTexture)
            .then(|| modifiers.value(RlvModifier::SetcamTexture).as_uuid())
            .flatten()
    }

    /// How far from the agent other avatars stay drawn in full while
    /// `@setcam_avdist` holds; anyone farther is drawn as a silhouette
    /// (`LLVOAvatar::isRlvSilhouette`). `None` when nothing holds it.
    ///
    /// The reference asks whether the behaviour is held and then reads the
    /// modifier, whose value in force is the largest distance any object asked
    /// for (or the `@setcam` holder's).
    #[must_use]
    pub fn silhouette_distance(&self) -> Option<f32> {
        self.has(RlvBehaviour::SetcamAvdist)
            .then(|| self.float(RlvModifier::SetcamAvdist))
    }

    /// The eye offset a modifier sets, in the agent's frame (x forward, y
    /// left, z up).
    fn eye_offset_value(&self) -> Option<[f32; 3]> {
        let modifiers = self.state.modifiers();
        modifiers
            .has_value(RlvModifier::SetcamEyeoffset)
            .then(|| modifiers.value(RlvModifier::SetcamEyeoffset).as_vector3())
            .flatten()
    }

    /// The eye-offset scale a modifier sets.
    fn eye_offset_scale_value(&self) -> Option<f32> {
        let modifiers = self.state.modifiers();
        modifiers
            .has_value(RlvModifier::SetcamEyeoffsetscale)
            .then(|| self.float(RlvModifier::SetcamEyeoffsetscale))
    }

    /// The focus offset a modifier sets, in the agent's frame.
    fn focus_offset_value(&self) -> Option<[f32; 3]> {
        let modifiers = self.state.modifiers();
        modifiers
            .has_value(RlvModifier::SetcamFocusoffset)
            .then(|| modifiers.value(RlvModifier::SetcamFocusoffset).as_vector3())
            .flatten()
    }
}

// ------------------------------------------------------------ the RLV view

/// What [`RlvCameraView`] last saw of the restrictions, to tell a toggle from
/// a steady state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Seen {
    /// `@setcam` was held.
    setcam: bool,
    /// The three offset behaviours were held, in [`OFFSET_LOCKS`] order.
    offsets: [bool; 3],
    /// `@setcam_unlock` was held.
    unlock: bool,
    /// The eye-offset modifier's value.
    eye_offset: Option<[f32; 3]>,
    /// The eye-offset scale modifier's value.
    eye_offset_scale: Option<f32>,
    /// The focus-offset modifier's value.
    focus_offset: Option<[f32; 3]>,
}

/// Which of the RLV view's three controls a forced command writes, and the
/// value it writes — `None` puts the control back to the user's own value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RlvCameraOffset {
    /// `@setcam_eyeoffset[:<x>/<y>/<z>]=force`: where the camera sits relative
    /// to the avatar, agent frame.
    Eye(Option<[f32; 3]>),
    /// `@setcam_eyeoffsetscale[:<scale>]=force`: how far along that offset.
    EyeScale(Option<f32>),
    /// `@setcam_focusoffset[:<x>/<y>/<z>]=force`: what the camera looks at
    /// relative to the avatar, agent frame.
    Focus(Option<[f32; 3]>),
}

/// The reference's `CAMERA_RLV_SETCAM_VIEW` camera preset and its three
/// controls.
///
/// While it is **active**, the camera's default eye offset, offset scale and
/// focus offset are the controls' values, each falling back to the user's own
/// where it has none — the reference copies the user's values into the
/// controls' defaults when it switches, which comes to the same thing, since
/// the user cannot change them while the preset is locked. It switches on when
/// an object takes the camera or pins an offset, or a forced offset leaves a
/// control set; it switches off when the last of those goes, unless something
/// still locks the preset (`RlvHandler::setCameraOverride`).
///
/// Every switch, either way, is a change of camera preset, which in the
/// reference puts the focus back on the avatar and undoes zoom and orbit
/// (`LLAgentCamera::switchCameraPreset`): [`take_preset_switched`] reports one.
/// Gaining `@setcam_unlock` resets the view (`handle_reset_view`):
/// [`take_reset_view`] reports that.
///
/// [`take_preset_switched`]: Self::take_preset_switched
/// [`take_reset_view`]: Self::take_reset_view
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RlvCameraView {
    /// Whether the RLV view is the current camera preset.
    active: bool,
    /// `CameraOffsetRLVaView`, when not at its default.
    eye_offset: Option<[f32; 3]>,
    /// `CameraOffsetScaleRLVa`, when not at its default.
    eye_offset_scale: Option<f32>,
    /// `FocusOffsetRLVaView`, when not at its default.
    focus_offset: Option<[f32; 3]>,
    /// What the last sync saw.
    seen: Seen,
    /// The preset switched since the consumer last asked.
    preset_switched: bool,
    /// `@setcam_unlock` was gained since the consumer last asked.
    reset_view: bool,
}

impl RlvCameraView {
    /// A view that has seen nothing held.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the RLV view is the current camera preset.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// The eye offset in force, agent frame (x forward, y left, z up), or
    /// `None` for the user's own.
    #[must_use]
    pub fn eye_offset(&self) -> Option<[f32; 3]> {
        self.eye_offset.filter(|_| self.active)
    }

    /// The eye-offset scale in force, or `None` for the user's own.
    #[must_use]
    pub fn eye_offset_scale(&self) -> Option<f32> {
        self.eye_offset_scale.filter(|_| self.active)
    }

    /// The focus offset in force, agent frame, or `None` for the user's own.
    #[must_use]
    pub fn focus_offset(&self) -> Option<[f32; 3]> {
        self.focus_offset.filter(|_| self.active)
    }

    /// Whether the camera preset switched since the last call: the consumer
    /// puts the focus back on the avatar and resets zoom and orbit.
    pub const fn take_preset_switched(&mut self) -> bool {
        core::mem::replace(&mut self.preset_switched, false)
    }

    /// Whether `@setcam_unlock` was gained since the last call: the consumer
    /// resets the camera view as the `Escape` key does.
    pub const fn take_reset_view(&mut self) -> bool {
        core::mem::replace(&mut self.reset_view, false)
    }

    /// Catch up with `state`: write the controls whose modifier changed and
    /// fire the toggles the reference's handlers fire on. Run it after every
    /// change to the held set; a sync that finds nothing new changes nothing.
    pub fn sync(&mut self, state: &RlvState) {
        let rules = state.camera();
        let now = Seen {
            setcam: rules.has(RlvBehaviour::Setcam),
            offsets: OFFSET_LOCKS.map(|lock| rules.has(lock)),
            unlock: rules.is_focus_locked_to_avatar(),
            eye_offset: rules.eye_offset_value(),
            eye_offset_scale: rules.eye_offset_scale_value(),
            focus_offset: rules.focus_offset_value(),
        };
        let before = core::mem::replace(&mut self.seen, now);
        if now == before {
            return;
        }
        // The value handlers: a modifier that changed writes its control, or
        // puts it back to the default when it lost its value.
        if now.eye_offset != before.eye_offset {
            self.eye_offset = now.eye_offset;
        }
        if now.eye_offset_scale != before.eye_offset_scale {
            self.eye_offset_scale = now.eye_offset_scale;
        }
        if now.focus_offset != before.focus_offset {
            self.focus_offset = now.focus_offset;
        }
        // The offsets' toggle handler: on when one is gained, off when one is
        // lost and none of the three modifiers has a value left.
        for (gained, lost) in now
            .offsets
            .iter()
            .zip(before.offsets)
            .map(|(&now, before)| (now && !before, !now && before))
        {
            if gained {
                self.set_override(true, &rules);
            } else if lost
                && now.eye_offset.is_none()
                && now.eye_offset_scale.is_none()
                && now.focus_offset.is_none()
            {
                self.set_override(false, &rules);
            }
        }
        // `@setcam`'s toggle handler.
        if now.setcam != before.setcam {
            self.set_override(now.setcam, &rules);
        }
        if now.unlock && !before.unlock {
            self.reset_view = true;
        }
    }

    /// Carry out a forced offset from `object`
    /// (`RlvForceCamEyeFocusOffsetHandler`): refused while another object holds
    /// `@setcam` or any offset is pinned by `=n`. The RLV view is switched on
    /// when a control is left set, and off when none is and nothing locks it.
    pub fn force_offset(
        &mut self,
        state: &RlvState,
        object: Uuid,
        offset: RlvCameraOffset,
    ) -> RlvOutcome {
        self.sync(state);
        let rules = state.camera();
        if !rules.can_change_preset(object) {
            return RlvOutcome::FailedLock;
        }
        match offset {
            RlvCameraOffset::Eye(value) => self.eye_offset = value,
            RlvCameraOffset::EyeScale(value) => self.eye_offset_scale = value,
            RlvCameraOffset::Focus(value) => self.focus_offset = value,
        }
        let any = self.eye_offset.is_some()
            || self.eye_offset_scale.is_some()
            || self.focus_offset.is_some();
        self.set_override(any, &rules);
        RlvOutcome::Success
    }

    /// `RlvHandler::setCameraOverride`: switch to the RLV view, or back from
    /// it unless something still locks it there.
    fn set_override(&mut self, on: bool, rules: &RlvCameraRules<'_>) {
        if on && !self.active {
            self.active = true;
            self.preset_switched = true;
        } else if !on && self.active && !rules.is_preset_locked() {
            self.active = false;
            self.preset_switched = true;
        }
    }
}

// ---------------------------------------------------------- forced commands

/// What `@setcam_focus` points the camera at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RlvFocusTarget {
    /// An object or an avatar by id; an avatar is looked at by its head.
    Object(Uuid),
    /// A point in the current region, region metres.
    Region([f32; 3]),
}

/// `@setcam_focus:<target>[;<distance>[;<direction>]]=force`: look at the
/// target from `distance` metres along `direction`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RlvCameraFocus {
    /// What to look at.
    pub target: RlvFocusTarget,
    /// How far from it, metres. `None` is the object's size (the length of its
    /// scale), or nothing at all for a point.
    pub distance: Option<f32>,
    /// From which way, the target to the camera. `None` keeps the side the
    /// camera is on now.
    pub direction: Option<[f32; 3]>,
}

/// Which camera mode `@setcam_mode` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlvCameraModeRequest {
    /// `mouselook`, refused by the camera while mouselook is blocked.
    Mouselook,
    /// `thirdperson`.
    ThirdPerson,
    /// `reset`, or no option: the view the `Escape` key resets to.
    Reset,
}

/// A camera `=force` command, read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RlvCameraForce {
    /// `@setcam_focus:…=force`.
    Focus(RlvCameraFocus),
    /// `@setcam_fov[:<radians>]=force`: the field of view, defaulting to the
    /// reference's 60°.
    Fov(f32),
    /// `@setcam_mode[:<mode>]=force`.
    Mode(RlvCameraModeRequest),
    /// `@setcam_eyeoffset`, `@setcam_eyeoffsetscale` or `@setcam_focusoffset`
    /// as `=force` — see [`RlvCameraView::force_offset`].
    Offset(RlvCameraOffset),
}

impl RlvCameraForce {
    /// Read a camera `=force` command; `Ok(None)` for any other command.
    ///
    /// # Errors
    ///
    /// [`RlvOutcome::FailedOption`] when the option does not parse.
    pub fn parse(command: &RlvCommand) -> Result<Option<Self>, RlvOutcome> {
        let option = command.option.as_deref().unwrap_or_default();
        let force = match command.behaviour {
            RlvBehaviour::SetcamFocus => Self::Focus(parse_focus(option)?),
            RlvBehaviour::SetcamFov => Self::Fov(if option.is_empty() {
                DEFAULT_FIELD_OF_VIEW
            } else {
                parse_prefix::<f32>(option).ok_or(RlvOutcome::FailedOption)?
            }),
            RlvBehaviour::SetcamMode => Self::Mode(match option {
                "mouselook" => RlvCameraModeRequest::Mouselook,
                "thirdperson" => RlvCameraModeRequest::ThirdPerson,
                "reset" | "" => RlvCameraModeRequest::Reset,
                _ => return Err(RlvOutcome::FailedOption),
            }),
            RlvBehaviour::SetcamEyeoffset => {
                Self::Offset(RlvCameraOffset::Eye(optional(option, parse_vector)?))
            }
            RlvBehaviour::SetcamEyeoffsetscale => Self::Offset(RlvCameraOffset::EyeScale(
                optional(option, parse_prefix::<f32>)?,
            )),
            RlvBehaviour::SetcamFocusoffset => {
                Self::Offset(RlvCameraOffset::Focus(optional(option, parse_vector)?))
            }
            _ => return Ok(None),
        };
        Ok(Some(force))
    }
}

/// An option that may be absent: `None` when it is, else what `parse` reads,
/// failing the command when it reads nothing.
fn optional<T>(option: &str, parse: impl Fn(&str) -> Option<T>) -> Result<Option<T>, RlvOutcome> {
    if option.is_empty() {
        Ok(None)
    } else {
        parse(option).map(Some).ok_or(RlvOutcome::FailedOption)
    }
}

/// `<uuid>|<x>/<y>/<z>[;<distance>[;<x>/<y>/<z>]]`, as
/// `RlvForceHandler<RLV_BHVR_SETCAM_FOCUS>` reads it. An empty distance or
/// direction field is the same as leaving it out.
fn parse_focus(option: &str) -> Result<RlvCameraFocus, RlvOutcome> {
    if option.is_empty() {
        return Err(RlvOutcome::FailedOption);
    }
    let mut fields = option.split(';');
    let target_field = fields.next().unwrap_or_default();
    let target = if let Some(id) = parse_uuid(target_field) {
        RlvFocusTarget::Object(id)
    } else if let Some(point) = parse_vector::<f32>(target_field) {
        RlvFocusTarget::Region(point)
    } else {
        return Err(RlvOutcome::FailedOption);
    };
    let distance = optional(fields.next().unwrap_or_default(), parse_prefix::<f32>)?;
    let direction = optional(fields.next().unwrap_or_default(), parse_vector::<f32>)?;
    Ok(RlvCameraFocus {
        target,
        distance,
        direction,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// What a failing test returns.
    type TestError = Box<dyn core::error::Error>;

    /// The collar the tests' commands come from.
    const COLLAR: Uuid = Uuid::from_u128(1);
    /// A second worn object.
    const CUFFS: Uuid = Uuid::from_u128(2);

    /// Apply `field` from `object`.
    fn apply(state: &mut RlvState, object: Uuid, field: &str) -> Result<RlvOutcome, TestError> {
        Ok(state.apply(object, &RlvCommand::parse_field(field)?))
    }

    /// Read a forced camera command.
    fn force(field: &str) -> Result<Result<Option<RlvCameraForce>, RlvOutcome>, TestError> {
        Ok(RlvCameraForce::parse(&RlvCommand::parse_field(field)?))
    }

    #[test]
    fn nothing_held_limits_nothing() {
        let state = RlvState::new();
        let rules = state.camera();
        assert!(rules.can_change_fov(COLLAR));
        assert!(rules.can_change_preset(COLLAR));
        assert!(rules.can_change_to_mouselook());
        assert!(!rules.is_distance_clamped());
        assert_eq!(rules.avatar_distance_limits(), None);
        assert_eq!(rules.fov_limits(), None);
        assert!(!rules.is_preset_locked());
    }

    #[test]
    fn a_bare_setcam_textures_forces_the_default_texture() -> Result<(), TestError> {
        let mut state = RlvState::new();
        assert_eq!(state.camera().forced_texture(), None);
        apply(&mut state, COLLAR, "setcam_textures=n")?;
        assert_eq!(
            state.camera().forced_texture(),
            Some(crate::modifier::IMG_DEFAULT)
        );
        apply(&mut state, COLLAR, "setcam_textures=y")?;
        assert_eq!(state.camera().forced_texture(), None);
        Ok(())
    }

    #[test]
    fn the_setcam_holder_alone_decides_the_forced_texture() -> Result<(), TestError> {
        let chosen = Uuid::from_u128(0x5e7);
        let mut state = RlvState::new();
        apply(&mut state, CUFFS, &format!("setcam_textures:{chosen}=n"))?;
        assert_eq!(state.camera().forced_texture(), Some(chosen));
        // The camera's holder set no texture, so nothing is forced while it
        // holds the camera, and the cuffs' texture is back once it lets go.
        apply(&mut state, COLLAR, "setcam=n")?;
        assert_eq!(state.camera().forced_texture(), None);
        apply(&mut state, COLLAR, "setcam=y")?;
        assert_eq!(state.camera().forced_texture(), Some(chosen));
        Ok(())
    }

    #[test]
    fn the_largest_silhouette_distance_is_in_force() -> Result<(), TestError> {
        let mut state = RlvState::new();
        assert_eq!(state.camera().silhouette_distance(), None);
        apply(&mut state, COLLAR, "setcam_avdist:4=n")?;
        apply(&mut state, CUFFS, "setcam_avdist:10=n")?;
        assert_eq!(state.camera().silhouette_distance(), Some(10.0));
        apply(&mut state, CUFFS, "setcam_avdist:10=y")?;
        assert_eq!(state.camera().silhouette_distance(), Some(4.0));
        // The deprecated synonym is the same restriction.
        apply(&mut state, CUFFS, "camavdist:2=n")?;
        assert_eq!(state.camera().silhouette_distance(), Some(4.0));
        apply(&mut state, COLLAR, "setcam_avdist:4=y")?;
        apply(&mut state, CUFFS, "camavdist:2=y")?;
        assert_eq!(state.camera().silhouette_distance(), None);
        Ok(())
    }

    #[test]
    fn a_distance_range_fills_the_side_nothing_limits() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, COLLAR, "setcam_avdistmax:4=n")?;
        assert_eq!(
            state.camera().avatar_distance_limits(),
            Some(RlvDistanceRange { min: 0.0, max: 4.0 })
        );
        apply(&mut state, CUFFS, "setcam_avdistmin:2=n")?;
        let range = state.camera().avatar_distance_limits();
        assert_eq!(range, Some(RlvDistanceRange { min: 2.0, max: 4.0 }));
        assert_eq!(range.map(|range| range.is_locked()), Some(false));
        apply(&mut state, COLLAR, "setcam_origindistmin:1=n")?;
        assert_eq!(
            state.camera().origin_distance_limits(),
            Some(RlvDistanceRange {
                min: 1.0,
                max: f32::MAX
            })
        );
        assert!(state.camera().is_distance_clamped());
        Ok(())
    }

    #[test]
    fn a_minimum_distance_blocks_mouselook_unless_it_is_zero() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, COLLAR, "setcam_avdistmin:0=n")?;
        assert!(state.camera().can_change_to_mouselook());
        apply(&mut state, COLLAR, "setcam_avdistmin:0=y")?;
        apply(&mut state, COLLAR, "setcam_avdistmin:1.5=n")?;
        assert!(!state.camera().can_change_to_mouselook());
        Ok(())
    }

    #[test]
    fn only_the_setcam_holder_can_block_mouselook() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, CUFFS, "setcam_mouselook=n")?;
        assert!(!state.camera().can_change_to_mouselook());
        apply(&mut state, COLLAR, "setcam=n")?;
        assert!(
            state.camera().can_change_to_mouselook(),
            "the cuffs' block does not count once the collar has the camera"
        );
        apply(&mut state, COLLAR, "setcam_mouselook=n")?;
        assert!(!state.camera().can_change_to_mouselook());
        Ok(())
    }

    #[test]
    fn setcam_gives_its_holder_alone_the_field_of_view() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, COLLAR, "setcam=n")?;
        let rules = state.camera();
        assert!(rules.can_change_fov(COLLAR));
        assert!(!rules.can_change_fov(CUFFS));
        assert!(rules.can_change_preset(COLLAR));
        assert!(!rules.can_change_preset(CUFFS));
        Ok(())
    }

    #[test]
    fn a_pinned_offset_locks_the_preset_for_everyone() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, COLLAR, "setcam_eyeoffset:-2/0/1=n")?;
        let rules = state.camera();
        assert!(rules.is_preset_locked());
        assert!(!rules.can_change_preset(COLLAR));
        Ok(())
    }

    #[test]
    fn the_fov_range_clamps_each_side_it_holds() -> Result<(), TestError> {
        let mut state = RlvState::new();
        apply(&mut state, COLLAR, "setcam_fovmin:0.5=n")?;
        let range = state.camera().fov_limits();
        assert_eq!(
            range,
            Some(RlvFovRange {
                min: Some(0.5),
                max: None
            })
        );
        assert_eq!(range.map(|range| range.clamp(0.2)), Some(0.5));
        assert_eq!(range.map(|range| range.clamp(2.0)), Some(2.0));
        apply(&mut state, CUFFS, "setcam_fovmax:1=n")?;
        assert_eq!(
            state.camera().fov_limits().map(|range| range.clamp(2.0)),
            Some(1.0)
        );
        Ok(())
    }

    #[test]
    fn a_pinned_eye_offset_switches_to_the_rlv_view_and_back() -> Result<(), TestError> {
        let mut state = RlvState::new();
        let mut view = RlvCameraView::new();
        apply(&mut state, COLLAR, "setcam_eyeoffset:-4/0/2=n")?;
        view.sync(&state);
        assert!(view.is_active());
        assert!(view.take_preset_switched());
        assert_eq!(view.eye_offset(), Some([-4.0, 0.0, 2.0]));
        assert_eq!(view.eye_offset_scale(), None, "the user's own scale");
        apply(&mut state, COLLAR, "setcam_eyeoffset:-4/0/2=y")?;
        view.sync(&state);
        assert!(!view.is_active());
        assert!(view.take_preset_switched());
        assert_eq!(view.eye_offset(), None);
        Ok(())
    }

    #[test]
    fn setcam_holds_the_view_after_the_offset_goes() -> Result<(), TestError> {
        let mut state = RlvState::new();
        let mut view = RlvCameraView::new();
        apply(&mut state, COLLAR, "setcam=n")?;
        apply(&mut state, COLLAR, "setcam_eyeoffsetscale:2=n")?;
        view.sync(&state);
        assert_eq!(view.eye_offset_scale(), Some(2.0));
        apply(&mut state, COLLAR, "setcam_eyeoffsetscale:2=y")?;
        view.sync(&state);
        assert!(view.is_active(), "@setcam still locks the preset");
        assert_eq!(view.eye_offset_scale(), None);
        apply(&mut state, COLLAR, "setcam=y")?;
        view.sync(&state);
        assert!(!view.is_active());
        Ok(())
    }

    #[test]
    fn a_resync_with_nothing_new_switches_nothing() -> Result<(), TestError> {
        let mut state = RlvState::new();
        let mut view = RlvCameraView::new();
        apply(&mut state, COLLAR, "setcam=n")?;
        view.sync(&state);
        assert!(view.take_preset_switched());
        view.sync(&state);
        assert!(!view.take_preset_switched());
        Ok(())
    }

    #[test]
    fn a_forced_offset_holds_the_view_until_it_is_reset() -> Result<(), TestError> {
        let mut state = RlvState::new();
        let mut view = RlvCameraView::new();
        assert_eq!(
            view.force_offset(
                &state,
                COLLAR,
                RlvCameraOffset::Focus(Some([2.0, 0.0, 1.0]))
            ),
            RlvOutcome::Success
        );
        assert!(view.is_active());
        assert_eq!(view.focus_offset(), Some([2.0, 0.0, 1.0]));
        assert_eq!(
            view.force_offset(&state, COLLAR, RlvCameraOffset::Focus(None)),
            RlvOutcome::Success
        );
        assert!(!view.is_active());
        apply(&mut state, CUFFS, "setcam_focusoffset:1/0/1=n")?;
        assert_eq!(
            view.force_offset(&state, COLLAR, RlvCameraOffset::Eye(None)),
            RlvOutcome::FailedLock,
            "a pinned offset refuses every forced one"
        );
        Ok(())
    }

    #[test]
    fn gaining_unlock_resets_the_view_once() -> Result<(), TestError> {
        let mut state = RlvState::new();
        let mut view = RlvCameraView::new();
        apply(&mut state, COLLAR, "setcam_unlock=n")?;
        view.sync(&state);
        assert!(view.take_reset_view());
        assert!(!view.take_reset_view());
        apply(&mut state, CUFFS, "setcam_unlock=n")?;
        view.sync(&state);
        assert!(!view.take_reset_view(), "already held");
        Ok(())
    }

    #[test]
    fn the_force_family_reads_its_options() -> Result<(), TestError> {
        assert_eq!(
            force("setcam_fov=force")?,
            Ok(Some(RlvCameraForce::Fov(DEFAULT_FIELD_OF_VIEW)))
        );
        assert_eq!(
            force("setcam_fov:0.75=force")?,
            Ok(Some(RlvCameraForce::Fov(0.75)))
        );
        assert_eq!(
            force("setcam_fov:wide=force")?,
            Err(RlvOutcome::FailedOption)
        );
        assert_eq!(
            force("setcam_mode=force")?,
            Ok(Some(RlvCameraForce::Mode(RlvCameraModeRequest::Reset)))
        );
        assert_eq!(
            force("setcam_mode:mouselook=force")?,
            Ok(Some(RlvCameraForce::Mode(RlvCameraModeRequest::Mouselook)))
        );
        assert_eq!(
            force("setcam_mode:flycam=force")?,
            Err(RlvOutcome::FailedOption)
        );
        assert_eq!(
            force("setcam_eyeoffset=force")?,
            Ok(Some(RlvCameraForce::Offset(RlvCameraOffset::Eye(None))))
        );
        assert_eq!(
            force("setcam_eyeoffset:1/2/3=force")?,
            Ok(Some(RlvCameraForce::Offset(RlvCameraOffset::Eye(Some([
                1.0, 2.0, 3.0
            ])))))
        );
        assert_eq!(
            force("setcam_eyeoffsetscale:x=force")?,
            Err(RlvOutcome::FailedOption)
        );
        assert_eq!(
            force("sit:00000000-0000-0000-0000-000000000000=force")?,
            Ok(None)
        );
        Ok(())
    }

    #[test]
    fn setcam_focus_takes_an_object_or_a_point() -> Result<(), TestError> {
        let object = Uuid::from_u128(0x42);
        assert_eq!(
            force(&format!("setcam_focus:{object}=force"))?,
            Ok(Some(RlvCameraForce::Focus(RlvCameraFocus {
                target: RlvFocusTarget::Object(object),
                distance: None,
                direction: None,
            })))
        );
        assert_eq!(
            force("setcam_focus:128/64/22;5;0/1/0=force")?,
            Ok(Some(RlvCameraForce::Focus(RlvCameraFocus {
                target: RlvFocusTarget::Region([128.0, 64.0, 22.0]),
                distance: Some(5.0),
                direction: Some([0.0, 1.0, 0.0]),
            })))
        );
        assert_eq!(
            force("setcam_focus:128/64/22;;0/1/0=force")?,
            Ok(Some(RlvCameraForce::Focus(RlvCameraFocus {
                target: RlvFocusTarget::Region([128.0, 64.0, 22.0]),
                distance: None,
                direction: Some([0.0, 1.0, 0.0]),
            })))
        );
        assert_eq!(force("setcam_focus=force")?, Err(RlvOutcome::FailedOption));
        assert_eq!(
            force("setcam_focus:nowhere=force")?,
            Err(RlvOutcome::FailedOption)
        );
        Ok(())
    }
}
