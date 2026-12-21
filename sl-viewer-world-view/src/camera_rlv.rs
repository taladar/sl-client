//! RLV's hold on the camera: the `@setcam_*` family enforced against the
//! camera-mode machine ([`crate::camera`]).
//!
//! The restrictions themselves are read by `sl-rlv` (its camera façade) and
//! kept current by the RLV layer in [`RlvCameraControls`]: the RLV view's
//! offsets, the preset switches and view resets it reports, and the limits the
//! held set imposes. This module is the camera's side of that, as the
//! reference's `LLAgentCamera` carries it out:
//!
//! - **the RLV view** (`CAMERA_RLV_SETCAM_VIEW`): a pinned or forced eye
//!   offset re-bases the rear-view orbit on it, a focus offset moves the point
//!   the follow looks at, and an offset scale stands in for the user's own
//!   `CameraOffsetScale` ([`rlv_orbit`], [`focus_shift`]). A switch of preset
//!   resets the orbit and puts the focus back on the avatar
//!   (`switchCameraPreset`);
//! - **distance clamps** (`@setcam_avdistmin/max`, `@setcam_origindistmin/max`):
//!   the third-person eye is held inside them, against the default camera
//!   position and then the avatar's head ([`clamp_camera`], the reference's
//!   `calcCameraPositionTargetGlobal`), and a zoom that would push further
//!   against a clamp it already met is refused ([`RlvDistanceHit`],
//!   `allowFocusOffsetChange`);
//! - **mouselook** is refused while blocked, and left if it becomes blocked;
//! - **`@setcam_unlock`** keeps the focus on the avatar;
//! - **forced commands** (`@setcam_mode`, `@setcam_focus`) arrive as
//!   [`CameraRequest`]s, which the camera plugin answers after the user's own
//!   switches.

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, Uuid, Vector};
use sl_viewer_kit::coords::sl_to_bevy_vec;
use sl_viewer_world_api::rlv::{RlvCameraControls, RlvCameraLimits, RlvDistanceRange};
use sl_viewer_world_api::{
    AvatarState, CAMERA_OFFSET, CameraLook, CameraLookTarget, CameraMode, CameraRequest, CameraRig,
    MAX_PITCH, ObjectState, ViewerCamera,
};

use crate::camera::{
    FOCUS_OFFSET, FocusTarget, flatten, leave_for_third_person, reset_view, vadd, vscale, vsub,
};

/// The nearest `@setcam_focus` puts the camera to what it looks at, metres —
/// a point target with no distance given would otherwise put the eye on it.
const MIN_LOOK_DISTANCE: f32 = 0.01;

/// How far `@setcam_focus` stands back from an avatar when no distance is
/// given, metres: the length of a standing avatar's bounding size, as the
/// reference takes an object's `getScale().magVec()`.
const AVATAR_LOOK_DISTANCE: f32 = 2.0;

/// Whether the camera met a distance clamp this frame, at its near or far end
/// — the reference's `m_fRlvMinDist` / `m_fRlvMaxDist`. Written by the pose
/// pass, read by the zoom, which refuses to push further against the clamp.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RlvDistanceHit {
    /// The eye was pulled out to a minimum distance.
    pub at_min: bool,
    /// The eye was pulled in to a maximum distance.
    pub at_max: bool,
}

impl RlvDistanceHit {
    /// Whether a zoom by `zoom_in` notches (positive is closer) is refused:
    /// closer while held at a minimum, further while held at a maximum.
    #[must_use]
    pub fn refuses_zoom(&self, zoom_in: f32) -> bool {
        (zoom_in > 0.0 && self.at_min) || (zoom_in < 0.0 && self.at_max)
    }
}

/// A camera offset in the Second Life agent frame (X forward, Y left, Z up)
/// as the rear-view orbit's `(azimuth, elevation, distance)` — the inverse of
/// what [`CameraRig`]'s default derives from `CAMERA_OFFSET`.
fn orbit_of_offset(offset: Vec3) -> (f32, f32, f32) {
    let horizontal = offset.x.hypot(offset.y);
    (
        (-offset.y).atan2(-offset.x),
        offset.z.atan2(horizontal),
        offset.length(),
    )
}

/// The rear-view orbit the follow uses: the rig's own, or — with an RLV eye
/// offset in force — the user's orbit and zoom re-based on that offset, so the
/// preset's view is where the orbit starts and the user's turns and zoom move
/// it from there (the reference scales its offset by `mCameraZoomFraction`
/// and orbits it by its own rotation the same way).
#[must_use]
pub fn rlv_orbit(rig: &CameraRig, eye_offset: Option<[f32; 3]>) -> (f32, f32, f32) {
    let Some(offset) = eye_offset else {
        return (rig.azimuth, rig.elevation, rig.distance);
    };
    let (default_azimuth, default_elevation, default_distance) = orbit_of_offset(CAMERA_OFFSET);
    let (azimuth, elevation, distance) = orbit_of_offset(Vec3::from_array(offset));
    let zoom = if default_distance > 0.0 {
        rig.distance / default_distance
    } else {
        1.0
    };
    (
        azimuth + rig.azimuth - default_azimuth,
        (elevation + rig.elevation - default_elevation).clamp(-MAX_PITCH, MAX_PITCH),
        distance * zoom,
    )
}

/// The orbit of the camera's default position for the clamp against it (the
/// reference's `posFocusCam`): the preset's offset at the user's zoom, without
/// the user's turns.
#[must_use]
pub fn origin_orbit(rig: &CameraRig, eye_offset: Option<[f32; 3]>) -> (f32, f32, f32) {
    let default = CameraRig::default();
    let mut unturned = default.clone();
    unturned.distance = rig.distance;
    rlv_orbit(&unturned, eye_offset)
}

/// How far an RLV focus offset moves the follow's focus point from where the
/// default one puts it, in the Bevy frame of an avatar facing `facing`. The
/// offset is in the agent frame, as the reference's `FocusOffsetRLVaView`.
#[must_use]
pub fn focus_shift(facing: Vec3, focus_offset: Option<[f32; 3]>) -> Vec3 {
    let Some(offset) = focus_offset else {
        return Vec3::ZERO;
    };
    let delta = vsub(Vec3::from_array(offset), FOCUS_OFFSET);
    let forward = flatten(facing);
    let left = Quat::from_rotation_y(core::f32::consts::FRAC_PI_2).mul_vec3(forward);
    vadd(
        vadd(vscale(forward, delta.x), vscale(left, delta.y)),
        vscale(Vec3::Y, delta.z),
    )
}

/// Hold `eye` within `range` of `reference`, along the line between them
/// (`clampCameraPosition`), noting which end it met in `hit`. An eye exactly
/// on the reference has no direction to be pushed out along and stays.
fn clamp_distance(
    eye: Vec3,
    reference: Vec3,
    range: RlvDistanceRange,
    hit: &mut RlvDistanceHit,
) -> Vec3 {
    let offset = vsub(eye, reference);
    let distance = offset.length();
    let scale = if distance > range.max {
        hit.at_max = true;
        range.max / distance
    } else if distance < range.min {
        hit.at_min = true;
        range.min / distance
    } else {
        return eye;
    };
    if scale.is_finite() {
        vadd(reference, vscale(offset, scale))
    } else {
        eye
    }
}

/// Hold the third-person `eye` within the RLV distance limits, as the
/// reference does: against the camera's default position (`origin`) unless
/// the avatar distance is locked, then against the avatar's `head` when that
/// distance is locked or no origin limit holds.
#[must_use]
pub fn clamp_camera(
    eye: Vec3,
    head: Vec3,
    origin: Vec3,
    limits: &RlvCameraLimits,
    hit: &mut RlvDistanceHit,
) -> Vec3 {
    let avatar_locked = limits
        .avatar_distance
        .is_some_and(|range| range.is_locked());
    let mut eye = eye;
    if let Some(range) = limits.origin_distance
        && !avatar_locked
    {
        eye = clamp_distance(eye, origin, range, hit);
    }
    if let Some(range) = limits.avatar_distance
        && (avatar_locked || limits.origin_distance.is_none())
    {
        eye = clamp_distance(eye, head, range, hit);
    }
    eye
}

/// Where `@setcam_focus` targets are found, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the object and avatar
/// mirrors and the world poses of their entities.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct LookTargets<'w, 's> {
    /// The object mirror.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatar mirror.
    avatars: Option<Res<'w, AvatarState>>,
    /// World poses.
    globals: Query<'w, 's, &'static GlobalTransform, Without<ViewerCamera>>,
}

impl LookTargets<'_, '_> {
    /// An object's centre and size, or an avatar's head and a standing
    /// avatar's size.
    fn find(&self, id: Uuid) -> Option<(Vec3, f32)> {
        let object = self.objects.as_deref().and_then(|objects| {
            objects
                .scoped_by_full_id(id)
                .into_iter()
                .find_map(|scoped| objects.objects().get(&scoped))
                .and_then(|tracked| {
                    let centre = self.globals.get(tracked.entity).ok()?.translation();
                    Some((centre, tracked.scale.length()))
                })
        });
        object.or_else(|| {
            let avatars = self.avatars.as_deref()?;
            let agent = AgentKey::from(id);
            let entity = avatars
                .head_socket_of(agent)
                .or_else(|| avatars.body_root_of(agent))?;
            let head = self.globals.get(entity).ok()?.translation();
            Some((head, AVATAR_LOOK_DISTANCE))
        })
    }

    /// The focus point a look asks for and the camera's offset from it, with
    /// the camera now at `eye`; `None` when its object is not in view.
    fn resolve(&self, look: &CameraLook, eye: Vec3) -> Option<(Vec3, Vec3)> {
        let to_bevy = |[x, y, z]: [f32; 3]| sl_to_bevy_vec(&Vector { x, y, z });
        let (target, size) = match look.target {
            CameraLookTarget::RegionPoint(point) => (to_bevy(point), 0.0),
            CameraLookTarget::Object(id) => self.find(id)?,
        };
        let distance = look.distance.unwrap_or(size).max(MIN_LOOK_DISTANCE);
        let direction = look
            .direction
            .map_or_else(|| vsub(eye, target), to_bevy)
            .try_normalize()
            .unwrap_or(Vec3::Y);
        Some((target, vscale(direction, distance)))
    }
}

/// Carry out what RLV asks of the camera this frame: the preset switches and
/// view resets the RLV view reports, the forced mode and focus requests, and
/// the standing rules — no mouselook while it is blocked, the focus on the
/// avatar under `@setcam_unlock`.
pub(crate) fn apply_rlv_camera(
    mut requests: MessageReader<CameraRequest>,
    controls: Option<ResMut<RlvCameraControls>>,
    mut mode: ResMut<CameraMode>,
    mut focus: ResMut<FocusTarget>,
    targets: LookTargets,
    mut cameras: Query<(&GlobalTransform, &mut CameraRig), With<ViewerCamera>>,
) {
    let Ok((camera, mut rig)) = cameras.single_mut() else {
        requests.clear();
        return;
    };
    let mut limits = RlvCameraLimits::default();
    if let Some(mut controls) = controls {
        limits = controls.limits;
        // Taking a flag that is not set changes nothing, so this must not mark
        // the resource changed every frame.
        let view = &mut controls.bypass_change_detection().view;
        if view.take_preset_switched() {
            rig.reset_orbit();
            if *focus != FocusTarget::Avatar {
                *focus = FocusTarget::Avatar;
            }
            info!("camera: RLV switched the camera preset; the view is reset");
        }
        if view.take_reset_view() {
            reset_view(&mut mode, &mut focus, &mut rig, "RLV @setcam_unlock");
        }
    }
    for request in requests.read() {
        match request {
            CameraRequest::Mouselook => {
                if limits.mouselook_blocked {
                    info!("camera: RLV refuses @setcam_mode:mouselook while mouselook is blocked");
                } else if *mode != CameraMode::Mouselook {
                    rig.aim_along(camera.forward().as_vec3());
                    info!("camera: {:?} → mouselook (RLV @setcam_mode)", *mode);
                    *mode = CameraMode::Mouselook;
                }
            }
            CameraRequest::ThirdPerson => {
                if *mode != CameraMode::ThirdPerson {
                    leave_for_third_person(&mut mode, &mut focus, &mut rig, "RLV @setcam_mode");
                }
            }
            CameraRequest::Reset => {
                reset_view(&mut mode, &mut focus, &mut rig, "RLV @setcam_mode");
            }
            CameraRequest::Look(look) => {
                let Some((target, offset)) = targets.resolve(look, camera.translation()) else {
                    warn!(?look, "camera: RLV @setcam_focus names nothing in view");
                    continue;
                };
                if *mode != CameraMode::ThirdPerson {
                    leave_for_third_person(&mut mode, &mut focus, &mut rig, "RLV @setcam_focus");
                }
                rig.set_point_offset(offset);
                *focus = FocusTarget::Point(target);
                info!(?target, "camera: RLV @setcam_focus looks at a point");
            }
        }
    }
    if limits.mouselook_blocked && *mode == CameraMode::Mouselook {
        leave_for_third_person(&mut mode, &mut focus, &mut rig, "RLV blocks mouselook");
    }
    if limits.focus_on_avatar && *mode == CameraMode::ThirdPerson && *focus != FocusTarget::Avatar {
        *focus = FocusTarget::Avatar;
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::camera::third_person_eye;

    /// Whether two points are within a millimetre.
    fn near(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1.0e-3
    }

    #[test]
    fn an_eye_offset_places_the_eye_where_it_says() {
        // An avatar at the origin facing Second Life east (Bevy +X); the offset
        // two metres to its left and one up.
        let offset = [0.0, 2.0, 1.0];
        let (azimuth, elevation, distance) = rlv_orbit(&CameraRig::default(), Some(offset));
        let eye = third_person_eye(Vec3::ZERO, Vec3::X, azimuth, elevation, distance);
        let expected = sl_to_bevy_vec(&Vector {
            x: 0.0,
            y: 2.0,
            z: 1.0,
        });
        assert!(near(eye, expected), "{eye:?} against {expected:?}");
    }

    #[test]
    fn no_eye_offset_keeps_the_rigs_orbit() {
        let rig = CameraRig {
            azimuth: 0.5,
            ..CameraRig::default()
        };
        let (azimuth, _, distance) = rlv_orbit(&rig, None);
        assert_eq!(azimuth.to_bits(), 0.5_f32.to_bits());
        assert_eq!(distance.to_bits(), rig.distance.to_bits());
    }

    #[test]
    fn the_user_zoom_scales_a_pinned_offset() {
        let rig = CameraRig {
            distance: CameraRig::default().distance * 2.0,
            ..CameraRig::default()
        };
        let (_, _, distance) = rlv_orbit(&rig, Some([-4.0, 0.0, 0.0]));
        assert!((distance - 8.0).abs() < 1.0e-4, "{distance}");
        let (_, _, origin) = origin_orbit(&rig, Some([-4.0, 0.0, 0.0]));
        assert!((origin - 8.0).abs() < 1.0e-4, "{origin}");
    }

    #[test]
    fn the_default_focus_offset_moves_nothing() {
        assert!(near(
            focus_shift(Vec3::X, Some(FOCUS_OFFSET.to_array())),
            Vec3::ZERO
        ));
        // One metre further left than the default, facing Bevy +X: Second
        // Life +Y is Bevy -Z.
        assert!(near(
            focus_shift(Vec3::X, Some([1.0, 1.0, 1.0])),
            Vec3::NEG_Z
        ));
    }

    #[test]
    fn a_far_eye_is_pulled_in_to_the_avatar_maximum() {
        let limits = RlvCameraLimits {
            avatar_distance: Some(RlvDistanceRange { min: 0.0, max: 2.0 }),
            ..RlvCameraLimits::default()
        };
        let mut hit = RlvDistanceHit::default();
        let eye = clamp_camera(
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::ZERO,
            &limits,
            &mut hit,
        );
        assert!(near(eye, Vec3::new(2.0, 0.0, 0.0)));
        assert_eq!(
            hit,
            RlvDistanceHit {
                at_min: false,
                at_max: true
            }
        );
        assert!(hit.refuses_zoom(-1.0));
        assert!(!hit.refuses_zoom(1.0));
    }

    #[test]
    fn an_origin_limit_takes_precedence_over_an_unlocked_avatar_one() {
        let limits = RlvCameraLimits {
            avatar_distance: Some(RlvDistanceRange { min: 0.0, max: 1.0 }),
            origin_distance: Some(RlvDistanceRange { min: 0.0, max: 3.0 }),
            ..RlvCameraLimits::default()
        };
        let mut hit = RlvDistanceHit::default();
        let origin = Vec3::new(-3.0, 0.0, 0.0);
        let eye = clamp_camera(
            Vec3::new(-8.0, 0.0, 0.0),
            Vec3::ZERO,
            origin,
            &limits,
            &mut hit,
        );
        // Held three metres from the origin; the avatar limit is not applied.
        assert!(near(eye, Vec3::new(-6.0, 0.0, 0.0)), "{eye:?}");
    }

    /// An app running [`apply_rlv_camera`] alone, in `mode`, under `limits`.
    fn rlv_camera_app(mode: CameraMode, limits: RlvCameraLimits) -> App {
        let mut app = App::new();
        app.insert_resource(mode)
            .insert_resource(FocusTarget::Point(Vec3::new(1.0, 2.0, 3.0)))
            .insert_resource(RlvCameraControls {
                limits,
                ..RlvCameraControls::default()
            })
            .add_message::<CameraRequest>()
            .add_systems(Update, apply_rlv_camera);
        app.world_mut().spawn((
            ViewerCamera,
            CameraRig::default(),
            GlobalTransform::default(),
        ));
        app
    }

    #[test]
    fn a_blocked_mouselook_is_left_and_not_entered_again() {
        let blocked = RlvCameraLimits {
            mouselook_blocked: true,
            ..RlvCameraLimits::default()
        };
        let mut app = rlv_camera_app(CameraMode::Mouselook, blocked);
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson
        );
        app.world_mut().write_message(CameraRequest::Mouselook);
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson
        );
    }

    #[test]
    fn a_forced_mode_is_carried_out_when_allowed() {
        let mut app = rlv_camera_app(CameraMode::ThirdPerson, RlvCameraLimits::default());
        app.world_mut().write_message(CameraRequest::Mouselook);
        app.update();
        assert_eq!(*app.world().resource::<CameraMode>(), CameraMode::Mouselook);
        app.world_mut().write_message(CameraRequest::Reset);
        app.update();
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson
        );
        assert_eq!(*app.world().resource::<FocusTarget>(), FocusTarget::Avatar);
    }

    #[test]
    fn unlock_holds_the_focus_on_the_avatar() {
        let unlock = RlvCameraLimits {
            focus_on_avatar: true,
            ..RlvCameraLimits::default()
        };
        let mut app = rlv_camera_app(CameraMode::ThirdPerson, unlock);
        app.update();
        assert_eq!(*app.world().resource::<FocusTarget>(), FocusTarget::Avatar);
    }

    #[test]
    fn a_forced_focus_on_a_point_looks_from_the_given_side() {
        let mut app = rlv_camera_app(CameraMode::Mouselook, RlvCameraLimits::default());
        app.world_mut()
            .write_message(CameraRequest::Look(CameraLook {
                target: CameraLookTarget::RegionPoint([10.0, 20.0, 30.0]),
                distance: Some(4.0),
                direction: Some([0.0, 0.0, 1.0]),
            }));
        app.update();
        let target = sl_to_bevy_vec(&Vector {
            x: 10.0,
            y: 20.0,
            z: 30.0,
        });
        assert_eq!(
            *app.world().resource::<CameraMode>(),
            CameraMode::ThirdPerson
        );
        assert_eq!(
            *app.world().resource::<FocusTarget>(),
            FocusTarget::Point(target)
        );
        let mut rigs = app.world_mut().query::<&CameraRig>();
        let offset = rigs.iter(app.world()).next().map(|rig| rig.point_offset);
        assert!(
            offset.is_some_and(|offset| near(offset, Vec3::new(0.0, 4.0, 0.0))),
            "{offset:?}"
        );
    }

    #[test]
    fn a_locked_avatar_distance_is_held_exactly() {
        let limits = RlvCameraLimits {
            avatar_distance: Some(RlvDistanceRange { min: 4.0, max: 4.0 }),
            origin_distance: Some(RlvDistanceRange { min: 0.0, max: 1.0 }),
            ..RlvCameraLimits::default()
        };
        let mut hit = RlvDistanceHit::default();
        let eye = clamp_camera(
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::ZERO,
            Vec3::ZERO,
            &limits,
            &mut hit,
        );
        assert!(near(eye, Vec3::new(0.0, 0.0, 4.0)), "{eye:?}");
        assert_eq!(
            hit,
            RlvDistanceHit {
                at_min: true,
                at_max: false
            }
        );
    }
}
