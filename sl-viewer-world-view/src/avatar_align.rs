//! **Turning the own avatar to an exact heading** (`viewer-avatar-alignment-tools`):
//! facing another avatar, stepping the heading by a few degrees, and snapping it
//! to a compass point — Firestorm's `FSAvatarAlignBase`.
//!
//! Everything that turns the avatar this way writes one [`AlignAvatar`]: the
//! **Compass** window ([`compass`]), Avatar ▸ Movement ▸ *Face nearest avatar*,
//! and the *Face Towards* entries of the avatar and attachment pies and of the
//! radar. The heading is handed to the movement driver
//! ([`AvatarControls::forced_heading`]), which states it to the simulator at
//! once, and the drawn body is snapped to it rather than eased, as the
//! reference's `snapAvatarBody` does. An avatar turned towards is snapped to
//! the facing the simulator last reported for it too
//! (`snapRemoteAvatarBody`), so the two are seen as they really stand.
//!
//! Bearings here are **compass** degrees: 0° is north, 90° east. A Second Life
//! heading (yaw) counts from east towards north; [`yaw_of_bearing`] and
//! [`bearing_of_yaw`] convert.
//!
//! # Deliberate differences from the reference
//!
//! - **A seated avatar is not turned.** Its seat owns its facing and the
//!   movement driver never states a rotation while it sits, so a turn would
//!   only be undone the next frame.
//!
//! Reference (Firestorm, read-only): `fsfloateravataralign.{h,cpp}`,
//! `Avatar.FaceNearest` / `Avatar.FaceTowards` / `Avatar.CanFaceTowards`
//! (`llviewermenu.cpp`).

pub mod compass;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{AgentKey, SlIdentity};
use sl_viewer_kit::coords::{sl_rotation_to_quat, sl_to_bevy_rotation};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::{AvatarControls, AvatarInterp, AvatarMotion, AvatarState};

use crate::movement::rotation_from_yaw;

/// How far away, in metres and in any direction, an avatar may be and still be
/// faced — the reference's `MAX_FACE_DISTANCE`.
pub const MAX_FACE_DISTANCE: f32 = 20.0;

/// The settings section the compass's form lives in.
const ALIGN_SECTION: &[&str] = &["avatar_align"];

/// The setting that opens the compass in its small form — the reference's own
/// name for it.
pub const SETTING_ALIGN_MINI: &str = "AvatarAlignMini";

/// Register the compass's settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        ALIGN_SECTION,
        SETTING_ALIGN_MINI,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-AvatarAlignMini",
    );
}

/// Turn the own avatar on the spot.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub enum AlignAvatar {
    /// To an absolute compass bearing, in degrees (`onClickCardinal`).
    Bearing(f32),
    /// By this many degrees, clockwise positive (`onClickRotate`).
    Turn(f32),
    /// To the nearest multiple of 45° (`onClickNearest`).
    NearestPoint,
    /// To face the nearest avatar within [`MAX_FACE_DISTANCE`]
    /// (`onClickFaceNearestAvatar`).
    FaceNearest,
    /// To face this avatar (`faceAvatar`).
    Face(AgentKey),
}

/// The Second Life heading (radians) of a compass bearing (degrees).
#[must_use]
pub fn yaw_of_bearing(bearing: f32) -> f32 {
    (90.0 - bearing).to_radians()
}

/// The compass bearing (degrees, `0.0..360.0`) of a Second Life heading
/// (radians).
#[must_use]
pub fn bearing_of_yaw(yaw: f32) -> f32 {
    wrap_bearing(90.0 - yaw.to_degrees())
}

/// A bearing folded into `0.0..360.0`.
#[must_use]
fn wrap_bearing(bearing: f32) -> f32 {
    let wrapped = bearing.rem_euclid(360.0);
    // `rem_euclid` rounds a tiny negative up to the modulus itself.
    if wrapped >= 360.0 { 0.0 } else { wrapped }
}

/// The multiple of 45° nearest to `bearing`.
#[must_use]
pub fn nearest_point(bearing: f32) -> f32 {
    wrap_bearing((bearing / 45.0).round() * 45.0)
}

/// The bearing from one Bevy-space position to another, or `None` when the
/// second is straight above or below the first and there is no way to face it.
#[must_use]
fn bearing_towards(from: Vec3, to: Vec3) -> Option<f32> {
    // Bevy's `-z` is Second Life's north, its `x` east.
    let (east, north) = (to.x - from.x, from.z - to.z);
    (east.hypot(north) > 1.0e-3).then(|| wrap_bearing(east.atan2(north).to_degrees()))
}

/// The nearest of `others` to `from` within [`MAX_FACE_DISTANCE`].
fn nearest_avatar(
    from: Vec3,
    others: impl IntoIterator<Item = (AgentKey, Vec3)>,
) -> Option<AgentKey> {
    others
        .into_iter()
        .map(|(agent, position)| (agent, position.distance(from)))
        .filter(|(_agent, distance)| *distance <= MAX_FACE_DISTANCE)
        .min_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(agent, _distance)| agent)
}

/// Where the avatars in the scene stand, and so which of them can be faced,
/// bundled as one [`SystemParam`] for the menus that offer it.
#[derive(Debug, SystemParam)]
pub struct AvatarFacing<'w, 's> {
    /// Who the own agent is.
    identity: Option<Res<'w, SlIdentity>>,
    /// The avatars in the scene.
    avatars: Option<Res<'w, AvatarState>>,
    /// Where their bodies are drawn.
    transforms: Query<'w, 's, &'static GlobalTransform>,
}

impl AvatarFacing<'_, '_> {
    /// The own agent.
    fn own(&self) -> Option<AgentKey> {
        self.identity.as_ref()?.agent_id
    }

    /// Where `agent`'s body is drawn, for an avatar the simulator streams in
    /// full; one known only as a dot on the map has no body to face.
    fn position_of(&self, agent: AgentKey) -> Option<Vec3> {
        let anchor = self.avatars.as_ref()?.body_root_of(agent)?;
        Some(self.transforms.get(anchor).ok()?.translation())
    }

    /// Whether `agent` is another avatar close enough to be faced — the
    /// reference's `Avatar.CanFaceTowards`.
    #[must_use]
    pub fn can_face(&self, agent: AgentKey) -> bool {
        let Some(own) = self.own() else {
            return false;
        };
        agent != own
            && self
                .position_of(own)
                .zip(self.position_of(agent))
                .is_some_and(|(from, to)| from.distance(to) <= MAX_FACE_DISTANCE)
    }

    /// The nearest other avatar within [`MAX_FACE_DISTANCE`].
    fn nearest(&self) -> Option<AgentKey> {
        let own = self.own()?;
        let from = self.position_of(own)?;
        let avatars = self.avatars.as_ref()?;
        nearest_avatar(
            from,
            avatars
                .objects
                .keys()
                .filter(|agent| **agent != own)
                .filter_map(|agent| Some((*agent, self.position_of(*agent)?))),
        )
    }

    /// The bearing from the own avatar to `agent`.
    fn bearing_to(&self, agent: AgentKey) -> Option<f32> {
        bearing_towards(self.position_of(self.own()?)?, self.position_of(agent)?)
    }
}

/// Carry out this frame's [`AlignAvatar`] requests, in order, each starting
/// from the heading the one before it left.
fn apply_align_requests(
    mut requests: MessageReader<AlignAvatar>,
    facing: AvatarFacing,
    mut bodies: Query<(&AvatarMotion, &mut AvatarInterp)>,
    mut controls: ResMut<AvatarControls>,
) {
    for request in requests.read() {
        let (Some(own), Some(avatars)) = (facing.own(), facing.avatars.as_ref()) else {
            continue;
        };
        if avatars.is_seated(own) {
            debug!("align: the avatar is seated, so its seat owns its facing");
            continue;
        }
        let held = controls
            .forced_heading
            .or_else(|| controls.held_heading())
            .map(bearing_of_yaw);
        let target = match *request {
            AlignAvatar::Face(agent) => Some(agent),
            AlignAvatar::FaceNearest => {
                let nearest = facing.nearest();
                if nearest.is_none() {
                    warn!("align: no avatar within {MAX_FACE_DISTANCE} m to face");
                }
                nearest
            }
            AlignAvatar::Bearing(_) | AlignAvatar::Turn(_) | AlignAvatar::NearestPoint => None,
        };
        let bearing = match *request {
            AlignAvatar::Bearing(bearing) => Some(wrap_bearing(bearing)),
            AlignAvatar::Turn(degrees) => held.map(|held| wrap_bearing(held + degrees)),
            AlignAvatar::NearestPoint => held.map(nearest_point),
            AlignAvatar::Face(_) | AlignAvatar::FaceNearest => {
                target.and_then(|agent| facing.bearing_to(agent))
            }
        };
        debug!("align: {request:?} from {held:?} turns towards {target:?}, to {bearing:?}");
        let Some(bearing) = bearing else {
            continue;
        };
        let yaw = yaw_of_bearing(bearing);
        controls.forced_heading = Some(yaw);
        // The bodies are drawn where they now face, without the turn's ease.
        if let Some(anchor) = avatars.body_root_of(own)
            && let Ok((_motion, mut interp)) = bodies.get_mut(anchor)
            && interp.apply_rotation
        {
            interp.rendered_rotation =
                sl_to_bevy_rotation().mul_quat(sl_rotation_to_quat(&rotation_from_yaw(yaw)));
        }
        if let Some(anchor) = target.and_then(|agent| avatars.body_root_of(agent))
            && let Ok((motion, mut interp)) = bodies.get_mut(anchor)
            && interp.apply_rotation
        {
            interp.rendered_rotation =
                sl_to_bevy_rotation().mul_quat(sl_rotation_to_quat(&motion.rotation));
        }
    }
}

/// Registers [`AlignAvatar`], what carries it out, and the Compass window.
#[derive(Debug, Clone, Copy, Default)]
pub struct AvatarAlignPlugin;

impl Plugin for AvatarAlignPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AvatarControls>()
            .add_message::<AlignAvatar>()
            .add_systems(
                Update,
                // Before the driver that takes the heading, and the
                // dead-reckoner that draws the body from it.
                apply_align_requests
                    .after(sl_viewer_world_avatar::avatars::update_avatar_objects)
                    .after(crate::arrival::slam_arrival_facing)
                    .before(crate::movement::drive_avatar_controls)
                    .before(crate::physics::drive_avatar_motion),
            );
        compass::build(app);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AlignAvatar, MAX_FACE_DISTANCE, apply_align_requests, bearing_of_yaw, bearing_towards,
        nearest_avatar, nearest_point, yaw_of_bearing,
    };
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, SlIdentity, Uuid};
    use sl_viewer_world_api::{AvatarControls, AvatarState};

    /// A distinct agent.
    fn agent(number: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(number))
    }

    /// Two bearings (or headings) within a thousandth of each other.
    fn close(left: f32, right: f32) -> bool {
        (left - right).abs() < 1.0e-3
    }

    /// North is a heading of a quarter turn from east, and the two conversions
    /// undo each other all the way round.
    #[test]
    fn bearings_and_headings_convert_both_ways() {
        assert!(close(yaw_of_bearing(90.0), 0.0), "east");
        assert!(
            close(yaw_of_bearing(0.0), core::f32::consts::FRAC_PI_2),
            "north"
        );
        for bearing in [0.0, 1.0, 45.0, 179.0, 270.0, 359.0] {
            let back = bearing_of_yaw(yaw_of_bearing(bearing));
            assert!(close(back, bearing), "{bearing} came back as {back}");
        }
    }

    /// The nearest compass point, with north reached from both sides.
    #[test]
    fn the_nearest_point_is_a_multiple_of_45() {
        assert!(close(nearest_point(22.0), 0.0));
        assert!(close(nearest_point(23.0), 45.0));
        assert!(close(nearest_point(350.0), 0.0));
        assert!(close(nearest_point(268.0), 270.0));
    }

    /// Bevy's axes are read as the compass's, and height is ignored except
    /// that something straight overhead has no bearing.
    #[test]
    fn a_bearing_is_read_off_the_ground_plane() {
        let from = Vec3::new(10.0, 20.0, -30.0);
        let north = bearing_towards(from, Vec3::new(10.0, 25.0, -35.0));
        assert!(north.is_some_and(|bearing| close(bearing, 0.0)));
        let east = bearing_towards(from, Vec3::new(15.0, 20.0, -30.0));
        assert!(east.is_some_and(|bearing| close(bearing, 90.0)));
        assert_eq!(bearing_towards(from, Vec3::new(10.0, 29.0, -30.0)), None);
    }

    /// The nearest avatar counts height, and nobody past the limit counts.
    #[test]
    fn the_nearest_avatar_is_within_the_limit() {
        let others = [
            (agent(1), Vec3::new(3.0, 15.0, 0.0)),
            (agent(2), Vec3::new(8.0, 0.0, 0.0)),
            (agent(3), Vec3::new(0.0, 0.0, MAX_FACE_DISTANCE + 1.0)),
        ];
        assert_eq!(nearest_avatar(Vec3::ZERO, others), Some(agent(2)));
        assert_eq!(nearest_avatar(Vec3::ZERO, others.into_iter().skip(2)), None);
    }

    /// An app holding a heading of `bearing`, which `requests` then turn;
    /// returns the bearing handed to the movement driver.
    fn turned(bearing: f32, requests: &[AlignAvatar]) -> Option<f32> {
        let mut app = App::new();
        app.add_message::<AlignAvatar>()
            .init_resource::<AvatarState>()
            .insert_resource(SlIdentity {
                agent_id: Some(agent(1)),
                ..Default::default()
            })
            .insert_resource(AvatarControls {
                yaw: yaw_of_bearing(bearing),
                seeded: true,
                ..Default::default()
            })
            .add_systems(Update, apply_align_requests);
        for request in requests {
            app.world_mut().write_message(*request);
        }
        app.update();
        app.world()
            .resource::<AvatarControls>()
            .forced_heading
            .map(bearing_of_yaw)
    }

    /// Steps add up within one frame, and wrap past north.
    #[test]
    fn steps_in_one_frame_add_up() {
        let bearing = turned(350.0, &[AlignAvatar::Turn(10.0), AlignAvatar::Turn(1.0)]);
        assert!(bearing.is_some_and(|bearing| close(bearing, 1.0)));
        let snapped = turned(100.0, &[AlignAvatar::NearestPoint]);
        assert!(snapped.is_some_and(|bearing| close(bearing, 90.0)));
        let absolute = turned(100.0, &[AlignAvatar::Bearing(225.0)]);
        assert!(absolute.is_some_and(|bearing| close(bearing, 225.0)));
    }

    /// With nobody about, facing the nearest avatar turns nothing, and neither
    /// does facing one that is not in the scene.
    #[test]
    fn facing_nobody_turns_nothing() {
        assert_eq!(turned(30.0, &[AlignAvatar::FaceNearest]), None);
        assert_eq!(turned(30.0, &[AlignAvatar::Face(agent(7))]), None);
    }
}
