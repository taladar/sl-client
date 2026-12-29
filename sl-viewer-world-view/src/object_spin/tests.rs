//! What [`drive_object_spin`](super::drive_object_spin) does to a spinning
//! linkset, on a clock the tests hold.

use core::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use sl_client_bevy::{
    CircuitId, ObjectKey, RegionLocalObjectId, Rotation, ScopedObjectId, Uuid, Vector, pcode,
};
use sl_viewer_kit::coords::sl_to_bevy_rotation;
use sl_viewer_world_api::{ObjectCategory, ObjectSpin, SceneObject, SelectionSet, fixture_object};
use sl_viewer_world_objects::objects::ObjectSlMotion;

use super::drive_object_spin;
use crate::physics::RegionTimeDilation;

/// A boxed error, so the tests can use `?`.
type TestError = Box<dyn core::error::Error>;

/// The unturned Second Life rotation.
const LEVEL: Rotation = Rotation {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    s: 1.0,
};

/// The spinning root's local id.
const ROOT: u32 = 1;

/// The spinning child's local id.
const CHILD: u32 = 2;

/// The scoped id of `local_id`.
fn scoped(local_id: u32) -> ScopedObjectId {
    ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(local_id))
}

/// What the object ingest path puts on a prim that spins about its parent
/// frame's Z by a quarter turn a second.
fn spinner(local_id: u32) -> Result<impl Bundle, TestError> {
    let mut object = fixture_object(pcode::PRIMITIVE);
    object.motion.angular_velocity = Vector {
        x: 0.0,
        y: 0.0,
        z: core::f32::consts::FRAC_PI_2,
    };
    Ok((
        ObjectSpin::of(&object).ok_or("the fixture does not spin")?,
        SceneObject {
            scoped_id: scoped(local_id),
            category: ObjectCategory::Prim,
        },
        ObjectSlMotion {
            position: object.motion.position,
            rotation: LEVEL,
            scale: object.scale,
            is_root: local_id == ROOT,
            attachment: false,
        },
        Transform::default(),
    ))
}

/// A spinning root with a spinning child, a second passing each frame. Returns
/// the app with the root's and the child's entities.
fn spinning_linkset() -> Result<(App, Entity, Entity), TestError> {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs(1)))
        .init_resource::<RegionTimeDilation>()
        .init_resource::<SelectionSet>()
        .add_systems(Update, drive_object_spin);
    // Virtual time clamps a frame to a quarter of a second otherwise.
    app.world_mut()
        .resource_mut::<Time<Virtual>>()
        .set_max_delta(Duration::from_secs(1));
    // The first frame has no time behind it.
    app.update();
    let root = app.world_mut().spawn(spinner(ROOT)?).id();
    let child = app.world_mut().spawn((spinner(CHILD)?, ChildOf(root))).id();
    Ok((app, root, child))
}

/// `quarters` quarter turns about Second Life's vertical.
fn about_up(quarters: f32) -> Quat {
    Quat::from_rotation_z(quarters * core::f32::consts::FRAC_PI_2)
}

/// Assert that `entity` is turned as `expected`, whichever sign its quaternion
/// has.
fn assert_turned(app: &App, entity: Entity, expected: Quat) -> Result<(), TestError> {
    let rotation = app
        .world()
        .get::<Transform>(entity)
        .ok_or("the entity has no transform")?
        .rotation;
    assert!(
        rotation.dot(expected).abs() > 1.0 - 1.0e-5,
        "turned to {rotation:?} rather than {expected:?}"
    );
    Ok(())
}

/// A root turns about the region's vertical, which is Bevy's Y, and a child turns
/// in its root's frame, on top of the turn the root carries it round by.
#[test]
fn a_root_and_its_child_each_turn_in_their_own_frame() -> Result<(), TestError> {
    let (mut app, root, child) = spinning_linkset()?;
    app.update();
    assert_turned(&app, root, sl_to_bevy_rotation().mul_quat(about_up(1.0)))?;
    assert_turned(&app, child, about_up(1.0))?;
    app.update();
    assert_turned(&app, root, sl_to_bevy_rotation().mul_quat(about_up(2.0)))?;
    assert_turned(&app, child, about_up(2.0))
}

/// Selecting a root stops its whole linkset at the authored rotation, leaves the
/// transform to the build tools, and letting it go starts the turn over from the
/// rotation they left.
#[test]
fn a_selected_linkset_is_held_at_its_authored_rotation() -> Result<(), TestError> {
    let (mut app, root, child) = spinning_linkset()?;
    app.update();
    app.world_mut().resource_mut::<SelectionSet>().insert(
        scoped(ROOT),
        ObjectKey::from(Uuid::from_u128(1)),
        root,
    );
    app.update();
    assert_turned(&app, root, sl_to_bevy_rotation())?;
    assert_turned(&app, child, Quat::IDENTITY)?;

    // The rotate handle's local echo: the mirror and the transform.
    let dragged = Rotation {
        x: core::f32::consts::FRAC_1_SQRT_2,
        y: 0.0,
        z: 0.0,
        s: core::f32::consts::FRAC_1_SQRT_2,
    };
    let dragged_quat = Quat::from_rotation_x(core::f32::consts::FRAC_PI_2);
    let echoed = sl_to_bevy_rotation().mul_quat(dragged_quat);
    app.world_mut()
        .get_mut::<ObjectSlMotion>(root)
        .ok_or("the root has no motion mirror")?
        .rotation = dragged;
    app.world_mut()
        .get_mut::<Transform>(root)
        .ok_or("the root has no transform")?
        .rotation = echoed;
    app.update();
    assert_turned(&app, root, echoed)?;

    app.world_mut().insert_resource(SelectionSet::default());
    app.update();
    assert_turned(
        &app,
        root,
        sl_to_bevy_rotation().mul_quat(about_up(1.0).mul_quat(dragged_quat)),
    )?;
    assert_turned(&app, child, about_up(1.0))
}

/// Selecting only the child (Edit Linked Parts) holds the child, not its root.
#[test]
fn a_selected_child_does_not_hold_its_root() -> Result<(), TestError> {
    let (mut app, root, child) = spinning_linkset()?;
    app.update();
    app.world_mut().resource_mut::<SelectionSet>().insert(
        scoped(CHILD),
        ObjectKey::from(Uuid::from_u128(2)),
        child,
    );
    app.update();
    assert_turned(&app, root, sl_to_bevy_rotation().mul_quat(about_up(2.0)))?;
    assert_turned(&app, child, Quat::IDENTITY)
}

/// A region running at half speed spins its objects at half speed; another
/// region's dilation does not touch them.
#[test]
fn a_slow_region_spins_its_objects_slower() -> Result<(), TestError> {
    use sl_client_bevy::{RegionHandle, SlEvent, SlSessionEvent};

    // The fixture object lives in region 0.
    for (region, quarters) in [(0, 0.5), (7, 1.0)] {
        let (mut app, _root, child) = spinning_linkset()?;
        app.add_message::<SlEvent>().add_systems(
            Update,
            crate::physics::ingest_time_dilation.before(drive_object_spin),
        );
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::TimeDilation {
                region_handle: RegionHandle(region),
                dilation: 0.5,
            }));
        app.update();
        assert_turned(&app, child, about_up(quarters))?;
    }
    Ok(())
}
