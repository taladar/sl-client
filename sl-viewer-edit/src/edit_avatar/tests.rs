//! Tests of the avatar selection switch and the poses it holds.

use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, CircuitId, ObjectExtraParams, ObjectKey, PrimLod, RegionLocalObjectId, Rotation,
    ScopedObjectId, SlIdentity, Uuid, Vector, pcode,
};
use sl_settings::{Scope, SettingValue};
use sl_viewer_settings::ViewerSettings;

use super::{
    AvatarPoseEdited, EditAvatarPlugin, avatars_selectable, heading_of, register_settings,
};
use crate::coords::sl_to_bevy_vec;
use crate::gizmos::GizmoInteraction;
use crate::objects::{ObjectCategory, ObjectSlMotion, SceneObject};
use crate::world_api::avatar_pose_override::{AvatarPoseOverrides, SETTING_ALLOW_SELECT_AVATAR};
use crate::world_api::{
    AvatarControls, AvatarState, CameraRequest, EditToolState, INITIAL_TREE_TIER, ObjectState,
    SelectionSet, ShapeFingerprint, TrackedObject, fixture_object,
};

/// The own agent of the fixture.
const OWN: u128 = 0xA1;
/// Another avatar of the fixture.
const OTHER: u128 = 0xB2;
/// A prim of the fixture.
const PRIM: u128 = 0xC3;

/// The fixture's scoped id for the object keyed `key`.
pub(crate) fn scoped(key: u128) -> ScopedObjectId {
    ScopedObjectId::new(
        CircuitId::new(1),
        RegionLocalObjectId::new(u32::try_from(key).unwrap_or(0)),
    )
}

/// A point, Second Life frame.
const fn at(x: f32, y: f32, z: f32) -> Vector {
    Vector { x, y, z }
}

/// A turn of `angle` radians about the Second Life up axis.
fn turned(angle: f32) -> Rotation {
    let half = angle * 0.5;
    Rotation {
        x: 0.0,
        y: 0.0,
        z: half.sin(),
        s: half.cos(),
    }
}

/// A tracked root object keyed `key`, drawn by `entity` (shared with the
/// selection's avatar-click test).
pub(crate) fn tracked(key: u128, entity: Entity, kind: u8) -> TrackedObject {
    TrackedObject {
        entity,
        full_key: ObjectKey::from(Uuid::from_u128(key)),
        geometry: entity,
        shape: ShapeFingerprint::of(&fixture_object(kind)),
        parent: scoped(key),
        is_root: true,
        parented: false,
        attachment_point: None,
        attachment_item: None,
        owner_id: AgentKey::from(Uuid::nil()),
        update_flags: 0,
        click_action: 0,
        material: 0,
        extra: ObjectExtraParams::default(),
        texture_animation: None,
        particles: None,
        text: String::new(),
        text_color: [0; 4],
        face_entities: Vec::new(),
        prim_lod: PrimLod::Low,
        tree_tier: INITIAL_TREE_TIER,
        animated: false,
        texture_entry: Vec::new(),
        media_url: None,
        scale: Vec3::ONE,
        local_echo: false,
    }
}

/// An app with the plugin, the switch at `allowed`, the own avatar, another
/// avatar and a prim, each a node at the origin. Returns the app and the three
/// nodes (own, other, prim).
fn fixture(allowed: bool) -> (App, [Entity; 3]) {
    let mut app = App::new();
    app.add_plugins(EditAvatarPlugin);
    let mut settings = ViewerSettings::declared_for_test(&[register_settings]);
    settings.set(
        Scope::Global,
        SETTING_ALLOW_SELECT_AVATAR,
        SettingValue::Bool(allowed),
    );
    app.insert_resource(settings)
        .init_resource::<GizmoInteraction>()
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<AvatarControls>()
        .insert_resource(EditToolState {
            active: true,
            ..EditToolState::default()
        })
        .insert_resource(SlIdentity {
            agent_id: Some(AgentKey::from(Uuid::from_u128(OWN))),
            ..SlIdentity::default()
        });
    let mut objects = ObjectState::default();
    let mut nodes = [Entity::PLACEHOLDER; 3];
    for ((key, kind, category), node) in [
        (OWN, pcode::AVATAR, ObjectCategory::Avatar),
        (OTHER, pcode::AVATAR, ObjectCategory::Avatar),
        (PRIM, pcode::PRIMITIVE, ObjectCategory::Prim),
    ]
    .into_iter()
    .zip(&mut nodes)
    {
        *node = app
            .world_mut()
            .spawn((
                SceneObject {
                    scoped_id: scoped(key),
                    category,
                },
                ObjectSlMotion {
                    position: at(0.0, 0.0, 0.0),
                    rotation: turned(0.0),
                    scale: at(1.0, 1.0, 1.0),
                    is_root: true,
                    attachment: false,
                },
                Transform::IDENTITY,
            ))
            .id();
        let _previous = objects.insert_tracked(scoped(key), tracked(key, *node, kind));
    }
    app.insert_resource(objects);
    (app, nodes)
}

/// The agent keyed `key`.
fn agent(key: u128) -> AgentKey {
    AgentKey::from(Uuid::from_u128(key))
}

/// Select the fixture objects keyed `keys`, drawn by the matching `nodes`.
fn select(app: &mut App, picks: &[(u128, Entity)]) {
    let mut selection = app.world_mut().resource_mut::<SelectionSet>();
    for (key, node) in picks {
        selection.insert(scoped(*key), ObjectKey::from(Uuid::from_u128(*key)), *node);
    }
}

/// `AllowSelectAvatar` is declared off and is not saved, as the reference's
/// `Persist` 0.
#[test]
fn the_switch_starts_off_and_is_not_saved() {
    let settings = ViewerSettings::declared_for_test(&[register_settings]);
    assert!(!avatars_selectable(Some(&settings)));
    assert!(!avatars_selectable(None));
    let declaration = settings.store().declaration(SETTING_ALLOW_SELECT_AVATAR);
    assert_eq!(
        declaration.map(sl_settings::SettingDecl::persist),
        Some(false)
    );
}

/// A rotation's heading is its turn about the up axis.
#[test]
fn a_heading_is_the_turn_about_up() {
    assert!((heading_of(&turned(0.7)) - 0.7).abs() < 1.0e-5);
    assert!((heading_of(&turned(-2.0)) + 2.0).abs() < 1.0e-5);
}

/// A moved avatar's node stays where it was put when the grid's update puts it
/// back, and the override is kept after the avatar is deselected.
#[test]
fn a_moved_avatar_is_held_against_the_grid() {
    let (mut app, [_own, other, _prim]) = fixture(true);
    select(&mut app, &[(OTHER, other)]);
    let put = at(10.0, 20.0, 30.0);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OTHER),
        position: Some(put.clone()),
        rotation: Some(turned(1.0)),
    });
    app.update();
    // The grid's next update for the avatar.
    if let Some(mut motion) = app.world_mut().get_mut::<ObjectSlMotion>(other) {
        motion.position = at(1.0, 1.0, 1.0);
        motion.rotation = turned(0.0);
    }
    app.world_mut().resource_mut::<SelectionSet>().clear();
    app.update();
    let motion = app.world().get::<ObjectSlMotion>(other).cloned();
    assert_eq!(motion.as_ref().map(|motion| &motion.position), Some(&put));
    assert_eq!(
        motion.as_ref().map(|motion| &motion.rotation),
        Some(&turned(1.0))
    );
    assert_eq!(
        app.world()
            .get::<Transform>(other)
            .map(|transform| transform.translation),
        Some(sl_to_bevy_vec(&put))
    );
    let held = app
        .world()
        .resource::<AvatarPoseOverrides>()
        .get(agent(OTHER))
        .cloned();
    assert_eq!(held.and_then(|held| held.position), Some(put));
}

/// Turning the own avatar turns the heading the movement controls hold, and
/// holds no rotation of its own; its position is held like anyone's.
#[test]
fn turning_the_own_avatar_turns_its_heading() {
    let (mut app, [own, _other, _prim]) = fixture(true);
    select(&mut app, &[(OWN, own)]);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OWN),
        position: Some(at(5.0, 5.0, 5.0)),
        rotation: Some(turned(1.25)),
    });
    app.update();
    let heading = app.world().resource::<AvatarControls>().forced_heading;
    assert!(heading.is_some_and(|heading| (heading - 1.25).abs() < 1.0e-5));
    let held = app
        .world()
        .resource::<AvatarPoseOverrides>()
        .get(agent(OWN))
        .cloned();
    assert_eq!(
        held.map(|held| (held.position, held.rotation)),
        Some((Some(at(5.0, 5.0, 5.0)), None))
    );
}

/// An edit while the switch is off holds nothing.
#[test]
fn an_edit_with_the_switch_off_holds_nothing() {
    let (mut app, _nodes) = fixture(false);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OTHER),
        position: Some(at(5.0, 5.0, 5.0)),
        rotation: None,
    });
    app.update();
    assert!(app.world().resource::<AvatarPoseOverrides>().is_empty());
}

/// Turning the switch off lets every held avatar go and deselects the
/// selected avatars, and only them.
#[test]
fn the_switch_going_off_releases_the_avatars() {
    let (mut app, [_own, other, prim]) = fixture(true);
    select(&mut app, &[(OTHER, other), (PRIM, prim)]);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OTHER),
        position: Some(at(5.0, 5.0, 5.0)),
        rotation: None,
    });
    app.update();
    assert!(!app.world().resource::<AvatarPoseOverrides>().is_empty());
    app.world_mut().resource_mut::<ViewerSettings>().set(
        Scope::Global,
        SETTING_ALLOW_SELECT_AVATAR,
        SettingValue::Bool(false),
    );
    app.update();
    assert!(app.world().resource::<AvatarPoseOverrides>().is_empty());
    let selection = app.world().resource::<SelectionSet>();
    assert!(!selection.is_selected(scoped(OTHER)));
    assert!(selection.is_selected(scoped(PRIM)));
}

/// A view reset lets a lone selected avatar go, and leaves the overrides alone
/// while more than the avatar is selected.
#[test]
fn a_view_reset_releases_a_lone_selected_avatar() {
    let (mut app, [_own, other, prim]) = fixture(true);
    select(&mut app, &[(PRIM, prim), (OTHER, other)]);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OTHER),
        position: Some(at(5.0, 5.0, 5.0)),
        rotation: None,
    });
    app.update();
    app.world_mut().write_message(CameraRequest::Reset);
    app.update();
    assert!(
        app.world()
            .resource::<AvatarPoseOverrides>()
            .get(agent(OTHER))
            .is_some(),
        "two objects are selected"
    );
    app.world_mut()
        .resource_mut::<SelectionSet>()
        .remove(scoped(PRIM));
    app.world_mut().write_message(CameraRequest::Reset);
    app.update();
    assert!(app.world().resource::<AvatarPoseOverrides>().is_empty());
}

/// An avatar that has left the scene is let go.
#[test]
fn a_departed_avatar_is_let_go() {
    let (mut app, _nodes) = fixture(true);
    app.world_mut().write_message(AvatarPoseEdited {
        scoped: scoped(OTHER),
        position: Some(at(5.0, 5.0, 5.0)),
        rotation: None,
    });
    app.update();
    assert!(!app.world().resource::<AvatarPoseOverrides>().is_empty());
    // The avatar layer, which draws no body for it.
    app.init_resource::<AvatarState>();
    app.update();
    assert!(app.world().resource::<AvatarPoseOverrides>().is_empty());
}
