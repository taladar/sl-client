use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_rlv::{RlvSphereFrame, RlvSphereMode, RlvSphereOrigin};

use super::{RlvSpherePass, SphereView, sphere_passes};

/// A sphere of `mode` measured from `origin`, with every other knob set to
/// something recognisable.
const fn sphere(mode: RlvSphereMode, origin: RlvSphereOrigin) -> RlvSphereFrame {
    RlvSphereFrame {
        mode,
        origin,
        params: [0.25, 0.5, 0.75, 1.0],
        dist_min: 2.0,
        dist_max: 6.0,
        value_min: 0.1,
        value_max: 0.9,
        keep_below_min: false,
        keep_beyond_max: true,
    }
}

/// A camera at `(1, 2, 3)` with the own avatar at `(10, 0, 0)`.
const fn view(avatar: Option<Vec3>) -> SphereView {
    SphereView {
        world_from_clip: Mat4::IDENTITY,
        camera: Vec3::new(1.0, 2.0, 3.0),
        avatar,
        far_plane: 4096.0,
    }
}

#[test]
fn a_blend_sphere_is_one_pass_carrying_its_knobs() {
    let passes = sphere_passes(
        &sphere(RlvSphereMode::Blend, RlvSphereOrigin::Avatar),
        &view(Some(Vec3::new(10.0, 0.0, 0.0))),
    );
    assert_eq!(
        passes,
        vec![RlvSpherePass {
            world_from_clip: Mat4::IDENTITY,
            origin: Vec4::new(10.0, 0.0, 0.0, 1.0),
            camera: Vec4::new(1.0, 2.0, 3.0, 1.0),
            ramp: Vec4::new(0.1, 2.0, 0.9, 6.0),
            params: Vec4::new(0.25, 0.5, 0.75, 1.0),
            extend: Vec2::new(0.0, 1.0),
            blur_direction: Vec2::ZERO,
            screen_res: Vec2::ONE,
            mode: 0,
            far_plane: 4096.0,
        }]
    );
}

#[test]
fn a_blur_sphere_is_a_horizontal_then_a_vertical_pass() {
    let passes = sphere_passes(
        &sphere(RlvSphereMode::BlurVariable, RlvSphereOrigin::Avatar),
        &view(None),
    );
    let directions: Vec<_> = passes.iter().map(|pass| pass.blur_direction).collect();
    assert_eq!(directions, vec![Vec2::X, Vec2::Y]);
    assert!(passes.iter().all(|pass| pass.mode == 2));
}

#[test]
fn the_origin_is_the_camera_or_the_avatar() {
    let avatar = Some(Vec3::new(10.0, 0.0, 0.0));
    let camera = sphere_passes(
        &sphere(RlvSphereMode::Pixelate, RlvSphereOrigin::Camera),
        &view(avatar),
    );
    assert_eq!(
        camera.first().map(|pass| pass.origin),
        Some(Vec4::new(1.0, 2.0, 3.0, 1.0))
    );
    // With no avatar in the scene yet the camera stands in for it.
    let no_avatar = sphere_passes(
        &sphere(RlvSphereMode::Pixelate, RlvSphereOrigin::Avatar),
        &view(None),
    );
    assert_eq!(
        no_avatar.first().map(|pass| pass.origin),
        Some(Vec4::new(1.0, 2.0, 3.0, 1.0))
    );
}
