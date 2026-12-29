//! **Reset Skeleton**, **Undeform Avatar** and **Reset Mesh LOD**: the ways
//! out of a broken avatar rig.
//!
//! A deformer animation, a mesh body taken off, or a joint pose that outlived
//! the animation that set it can leave an avatar's skeleton out of shape. The
//! reference rebuilds it with `LLVOAvatar::resetSkeleton`, offered on every
//! avatar and attachment menu (`Avatar.ResetSkeleton`,
//! `Avatar.ResetSkeletonAndAnimations`), on an animated object's menu, and
//! under Avatar ▸ Avatar Health. A reset here does what that rebuild does to
//! the state this viewer keeps (`apply_skeleton_resets`):
//!
//! - the joint position overrides of rigged meshes the avatar no longer wears
//!   are dropped and the rest are kept — the reference clears every
//!   attachment override and adds back those of the attachments still worn
//!   ([`AvatarState::retain_joint_overrides`]);
//! - the avatar's last appearance is applied again, re-shaping the body and
//!   the skeleton from it (`applyParsedAppearanceMessage` with `slam_params`);
//! - the **held pose** goes: a joint keeps the last value any animation gave
//!   it, as in the reference, until a reset rebuilds the joints, so the
//!   held pose is dropped on the CPU and the avatar's GPU pose slot is given
//!   a fresh occupancy stamp, which clears its held rows;
//! - with animations, the own avatar's animations are stopped as *Stop
//!   Avatar Animations* stops them (`stopCurrentAnimations`), and the body
//!   physics simulation starts again from rest (Firestorm's re-registered
//!   physics motion). Another avatar's motions are re-created at the time
//!   they had reached (`flushAllMotions`), which here, where a motion is
//!   nothing but its clock, changes nothing.
//!
//! An animated object's control avatar is reset the same way: its linkset's
//! overrides pruned to the rigged meshes it still carries and its GPU held
//! rows cleared.
//!
//! **The own avatar's reset is shared.** As in the reference, resetting it
//! sends a `ViewerEffect` of type `ResetSkeleton` naming the own avatar (17
//! bytes: the target and a flags byte whose bit 0 resets the animations),
//! which other viewers act on, and applies it here at once. A reset effect
//! another avatar sends is applied to that avatar when it names the sender
//! itself, and to nobody otherwise (`received_reset`); an echo of our own
//! is ignored, since it was applied when sent.
//!
//! **Undeform Avatar** (Firestorm's `FSToolsUndeform`) resets the own
//! skeleton and animations locally — no effect is sent — and then plays the
//! animation [`SETTING_UNDEFORM_ANIMATION`] names, a full-priority pose that
//! sets every joint back where it belongs, through the grid, so that other
//! viewers undo the deformation too.
//!
//! **Reset Mesh LOD** (Firestorm's `reset_mesh_lod`) asks every mesh an
//! avatar wears for its finest level of detail, as `forceLOD(LOD_HIGH)`
//! does; the level-of-detail pass ranks it again afterwards.
//!
//! Deliberate differences: the reference's top-menu *Reset skeleton* does
//! nothing while nothing is selected, and resets the own avatar here (as its
//! *Reset skeleton and animations* does); the keyframe cache the reference
//! flushes with an avatar's animations is not flushed (a decoded animation
//! here cannot go stale); and the reference's warning about a reset effect
//! that names an object rather than an avatar is a debug line.

use std::collections::HashSet;

use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, AnimationKey, Command, ObjectKey, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
    Uuid, ViewerEffect, ViewerEffectData, ViewerEffectType,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::edit_selection::SelectionSet;
use sl_viewer_world_api::{AvatarState, ObjectState, PoseSlotKey};
use sl_viewer_world_objects::meshes::MeshManager;

use crate::animations::AnimationPlayback;
use crate::animesh::{ControlAvatarState, animesh_root};
use crate::body_physics::BodyPhysicsMotion;
use crate::gpu_avatars::stage::GpuAvatarRegistry;
use crate::stop_animations::StopOwnAnimations;

/// The animation *Undeform Avatar* plays after its reset — the reference's
/// `FSUndeformUUID`, whose default is Firestorm's undeform pose.
pub const SETTING_UNDEFORM_ANIMATION: &str = "FSUndeformUUID";

/// [`SETTING_UNDEFORM_ANIMATION`]'s default: Firestorm's undeform pose.
pub const DEFAULT_UNDEFORM_ANIMATION: Uuid =
    Uuid::from_u128(0x44e9_8907_3764_119f_1c13_cba9_945d_2ff4);

/// The settings section the setting is stored in.
const ANIMATION_SECTION: &[&str] = &["animation"];

/// How long a sent reset effect lasts: `LLHUDEffect`'s default duration.
const RESET_EFFECT_DURATION: f32 = 1.0;

/// A sent reset effect's colour: `LLHUDEffect`'s default (`LLColor4U()`).
const RESET_EFFECT_COLOR: [u8; 4] = [0, 0, 0, 255];

/// Whose skeleton a [`ResetSkeleton`] resets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkeletonOf {
    /// An avatar's, own or another's.
    Avatar(AgentKey),
    /// The control avatar of the animated object whose root this is.
    Animesh(ObjectKey),
    /// The avatar the selection's primary object belongs to — the object
    /// itself, the avatar wearing it, or the animated object it is part of —
    /// or the own avatar when nothing is selected: Avatar Health's entries.
    SelectedOrOwn,
}

/// Reset a skeleton (the reference's `resetSkeleton`); see the module
/// documentation for what it does.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResetSkeleton {
    /// Whose skeleton.
    pub of: SkeletonOf,
    /// Whether the animations are reset as well.
    pub animations: bool,
}

/// Avatar Health ▸ *Undeform Avatar* for the own avatar.
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UndeformOwnAvatar;

/// Ask every mesh `agent` wears for its finest level of detail.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResetMeshLod {
    /// The avatar whose worn meshes are asked.
    pub agent: AgentKey,
}

/// A skeleton whose reset is applied in this viewer: requested here, or
/// received from the avatar it belongs to.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalSkeletonReset {
    /// Whose skeleton: never [`SkeletonOf::SelectedOrOwn`], which is resolved
    /// before.
    of: SkeletonOf,
    /// Whether the animations are reset as well.
    animations: bool,
}

/// Whether an *Undeform Avatar* still has its animation to play, once the
/// reset's stop has gone out.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingUndeform(bool);

/// Registers [`SETTING_UNDEFORM_ANIMATION`].
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        ANIMATION_SECTION,
        SETTING_UNDEFORM_ANIMATION,
        sl_settings::SettingValue::String(DEFAULT_UNDEFORM_ANIMATION.to_string()),
        "setting-desc-FSUndeformUUID",
    );
}

/// Wire the resets into `app`: the messages, and the systems in the order
/// the requests, the received effects, the reset itself, the own avatar's
/// stop and the undeform animation need.
pub(crate) fn build(app: &mut App) {
    app.add_message::<ResetSkeleton>()
        .add_message::<UndeformOwnAvatar>()
        .add_message::<ResetMeshLod>()
        .add_message::<LocalSkeletonReset>()
        .init_resource::<PendingUndeform>()
        .add_systems(
            Update,
            (
                (
                    (request_skeleton_resets, receive_skeleton_reset_effects),
                    apply_skeleton_resets,
                )
                    .chain()
                    .before(crate::stop_animations::stop_own_animations)
                    .before(sl_viewer_world_api::WorldPhase::AvatarSkeletonsDriven)
                    .before(crate::animesh::drive_control_avatars),
                play_undeform_animation.after(crate::stop_animations::stop_own_animations),
                reset_mesh_lods,
            ),
        );
}

/// The avatar or animated object the selection's primary object belongs to,
/// as the reference's `find_avatar_from_object` finds it: the object itself
/// when it is an avatar, the avatar wearing it, or the animated object it is
/// a part of.
fn selected_skeleton(
    selection: Option<&SelectionSet>,
    objects: &ObjectState,
    avatars: &AvatarState,
) -> Option<SkeletonOf> {
    let scoped = selection?.primary()?.scoped;
    if let Some(agent) = avatars.wearer_of(scoped) {
        return Some(SkeletonOf::Avatar(agent));
    }
    animesh_root(objects, scoped).map(|(object, _entity)| SkeletonOf::Animesh(object))
}

/// The skeleton a reset effect asks this viewer to reset, and whether with
/// its animations: the sending avatar's own, when the effect names the sender
/// (or nobody, which means the sender) and the sender is not `own`. The
/// reference resets an avatar's skeleton on its owner's word only.
pub(crate) fn received_reset(
    effect: &ViewerEffect,
    own: Option<AgentKey>,
) -> Option<(AgentKey, bool)> {
    let ViewerEffectData::ResetSkeleton {
        target,
        reset_animations,
        ..
    } = &effect.data
    else {
        return None;
    };
    if effect.effect_type != ViewerEffectType::ResetSkeleton || own == Some(effect.agent_id) {
        return None;
    }
    let source = effect.agent_id;
    let target = target.map_or_else(|| source.uuid(), |key| key.uuid());
    if target != source.uuid() {
        debug!("{source} sent a skeleton reset for {target}, which only its owner may reset");
        return None;
    }
    Some((source, *reset_animations))
}

/// The reset effect announcing the own avatar's reset to other viewers.
fn reset_effect(own: AgentKey, animations: bool) -> ViewerEffect {
    ViewerEffect {
        id: Uuid::new_v4(),
        agent_id: own,
        effect_type: ViewerEffectType::ResetSkeleton,
        duration: RESET_EFFECT_DURATION,
        color: RESET_EFFECT_COLOR,
        data: ViewerEffectData::ResetSkeleton {
            target: Some(ObjectKey::from(own.uuid())),
            reset_animations: animations,
            reserved_flags: 0,
        },
    }
}

/// What a reset request reads to resolve its target, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ResetTargets<'w> {
    /// Who the own avatar is.
    identity: Res<'w, SlIdentity>,
    /// The selection Avatar Health's entries reset the avatar of.
    selection: Option<Res<'w, SelectionSet>>,
    /// The objects, through which a selected part finds its animated root.
    objects: Res<'w, ObjectState>,
    /// The avatars, through which a selected attachment finds its wearer.
    avatars: Res<'w, AvatarState>,
    /// Which animation *Undeform Avatar* plays.
    settings: Option<Res<'w, ViewerSettings>>,
}

/// Resolve this frame's [`ResetSkeleton`] and [`UndeformOwnAvatar`]
/// requests: announce an own-avatar reset to other viewers, and pass every
/// reset on to [`apply_skeleton_resets`].
pub(crate) fn request_skeleton_resets(
    mut requests: MessageReader<ResetSkeleton>,
    mut undeforms: MessageReader<UndeformOwnAvatar>,
    targets: ResetTargets,
    mut pending: ResMut<PendingUndeform>,
    mut commands: MessageWriter<SlCommand>,
    mut local: MessageWriter<LocalSkeletonReset>,
) {
    let own = targets.identity.agent_id;
    for request in requests.read() {
        let of = match request.of {
            SkeletonOf::SelectedOrOwn => {
                match selected_skeleton(
                    targets.selection.as_deref(),
                    &targets.objects,
                    &targets.avatars,
                )
                .or_else(|| own.map(SkeletonOf::Avatar))
                {
                    Some(of) => of,
                    None => {
                        warn!("asked to reset the own skeleton before logging in");
                        continue;
                    }
                }
            }
            other => other,
        };
        if let (SkeletonOf::Avatar(agent), Some(own)) = (of, own)
            && agent == own
        {
            commands.write(SlCommand(Command::ViewerEffect(vec![reset_effect(
                own,
                request.animations,
            )])));
        }
        local.write(LocalSkeletonReset {
            of,
            animations: request.animations,
        });
    }
    if undeforms.read().count() == 0 {
        return;
    }
    let Some(own) = own else {
        warn!("asked to undeform the own avatar before logging in");
        return;
    };
    local.write(LocalSkeletonReset {
        of: SkeletonOf::Avatar(own),
        animations: true,
    });
    pending.0 = true;
    // The animation is checked now, so a broken setting is reported against
    // the click that used it.
    if undeform_animation(targets.settings.as_deref()).is_none() {
        warn!("{SETTING_UNDEFORM_ANIMATION} names no animation, so the undeform plays none");
    }
}

/// The animation *Undeform Avatar* plays: [`SETTING_UNDEFORM_ANIMATION`],
/// or its default without a settings store. `None` when the setting is not a
/// key, which the reference's `FSPose::setPose` skips the same way.
fn undeform_animation(settings: Option<&ViewerSettings>) -> Option<Uuid> {
    let Some(settings) = settings else {
        return Some(DEFAULT_UNDEFORM_ANIMATION);
    };
    let text = settings.store().get_str(SETTING_UNDEFORM_ANIMATION).ok()?;
    Uuid::parse_str(text.trim()).ok().filter(|id| !id.is_nil())
}

/// Turn every reset effect another avatar sent about itself into a reset
/// here ([`received_reset`]), for the avatars this viewer draws.
pub(crate) fn receive_skeleton_reset_effects(
    identity: Res<SlIdentity>,
    avatars: Res<AvatarState>,
    mut events: MessageReader<SlEvent>,
    mut local: MessageWriter<LocalSkeletonReset>,
) {
    for event in events.read() {
        let SlSessionEvent::ViewerEffect(effects) = &event.0 else {
            continue;
        };
        for effect in effects {
            let Some((agent, animations)) = received_reset(effect, identity.agent_id) else {
                continue;
            };
            if avatars.anchor_of(agent).is_none() {
                continue;
            }
            local.write(LocalSkeletonReset {
                of: SkeletonOf::Avatar(agent),
                animations,
            });
        }
    }
}

/// The mesh assets `agent` wears now: the meshes of every object hanging off
/// its avatar.
fn worn_meshes(objects: &ObjectState, avatars: &AvatarState, agent: AgentKey) -> HashSet<Uuid> {
    objects
        .objects()
        .iter()
        .filter(|(scoped, _tracked)| avatars.wearer_of(**scoped) == Some(agent))
        .filter_map(|(_scoped, tracked)| tracked.shape.mesh_key())
        .map(|key| key.uuid())
        .collect()
}

/// The mesh assets the animated object whose root is `object` carries now.
fn linked_meshes(objects: &ObjectState, object: ObjectKey) -> HashSet<Uuid> {
    objects
        .objects()
        .iter()
        .filter(|(scoped, _tracked)| {
            animesh_root(objects, **scoped).is_some_and(|(root, _entity)| root == object)
        })
        .filter_map(|(_scoped, tracked)| tracked.shape.mesh_key())
        .map(|key| key.uuid())
        .collect()
}

/// The pose state a reset clears, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct PoseStores<'w> {
    /// The avatars' held poses on the CPU.
    playback: ResMut<'w, AnimationPlayback>,
    /// The avatars' body-physics simulations.
    physics: ResMut<'w, BodyPhysicsMotion>,
    /// The animated objects' control avatars.
    control: ResMut<'w, ControlAvatarState>,
    /// The GPU pose slots, absent where avatars are posed without one.
    gpu: Option<ResMut<'w, GpuAvatarRegistry>>,
}

/// Carry out this frame's resets; see the module documentation for what one
/// does.
pub(crate) fn apply_skeleton_resets(
    mut resets: MessageReader<LocalSkeletonReset>,
    identity: Res<SlIdentity>,
    objects: Res<ObjectState>,
    mut avatars: ResMut<AvatarState>,
    mut stores: PoseStores,
    mut stops: MessageWriter<StopOwnAnimations>,
) {
    for reset in resets.read() {
        match reset.of {
            SkeletonOf::Avatar(agent) => {
                // `resetSkeleton` refuses an avatar it has no appearance for:
                // there is nothing to rebuild it from.
                if !avatars.appearances.contains_key(&agent) {
                    warn!("cannot reset {agent}'s skeleton: no appearance has arrived for it yet");
                    continue;
                }
                let worn = worn_meshes(&objects, &avatars, agent);
                let dropped = avatars.retain_joint_overrides(agent, |mesh| worn.contains(&mesh));
                avatars.appearance_dirty.insert(agent);
                avatars.bump_pose_inputs();
                let held = stores.playback.release_held(agent);
                let gpu_held = stores
                    .gpu
                    .as_deref_mut()
                    .is_some_and(|gpu| gpu.release_held(PoseSlotKey::Avatar(agent)));
                if reset.animations {
                    if identity.agent_id == Some(agent) {
                        stops.write(StopOwnAnimations { revoke: false });
                    }
                    let _restarted = stores.physics.restart(agent);
                }
                info!(
                    "reset {agent}'s skeleton (animations: {}, overrides of {dropped} mesh(es) \
                     no longer worn dropped, held pose released: {})",
                    reset.animations,
                    held || gpu_held
                );
            }
            SkeletonOf::Animesh(object) => {
                if !stores.control.has_control_avatar(object) {
                    debug!("{object} has no control avatar to reset");
                    continue;
                }
                let linked = linked_meshes(&objects, object);
                let dropped = stores
                    .control
                    .retain_overrides(object, |mesh| linked.contains(&mesh));
                let held = stores.control.release_held(object);
                let gpu_held = stores
                    .gpu
                    .as_deref_mut()
                    .is_some_and(|gpu| gpu.release_held(PoseSlotKey::Animesh(object)));
                info!(
                    "reset the skeleton of animated object {object} (overrides of {dropped} \
                     mesh(es) no longer linked dropped, held pose released: {})",
                    held || gpu_held
                );
            }
            SkeletonOf::SelectedOrOwn => {
                debug!("an unresolved skeleton reset reached the reset itself");
            }
        }
    }
}

/// Play *Undeform Avatar*'s animation, after the reset's stop went out (the
/// reference resets, which stops, and then starts the pose).
pub(crate) fn play_undeform_animation(
    settings: Option<Res<ViewerSettings>>,
    mut pending: ResMut<PendingUndeform>,
    mut commands: MessageWriter<SlCommand>,
) {
    if !std::mem::take(&mut pending.0) {
        return;
    }
    if let Some(animation) = undeform_animation(settings.as_deref()) {
        commands.write(SlCommand(Command::PlayAnimation(AnimationKey::from(
            animation,
        ))));
    }
}

/// Carry out this frame's [`ResetMeshLod`] requests: every mesh the avatar
/// wears is asked for its finest level of detail.
pub(crate) fn reset_mesh_lods(
    mut requests: MessageReader<ResetMeshLod>,
    objects: Res<ObjectState>,
    avatars: Res<AvatarState>,
    meshes: Option<ResMut<MeshManager>>,
) {
    let Some(mut meshes) = meshes else {
        requests.clear();
        return;
    };
    for request in requests.read() {
        let worn = worn_meshes(&objects, &avatars, request.agent);
        let changed = worn
            .iter()
            .filter(|&&mesh| meshes.force_finest_lod(sl_client_bevy::MeshKey::from(mesh)))
            .count();
        info!(
            "reset the mesh levels of detail {} wears: {changed} of {} mesh(es) asked for their \
             finest level",
            request.agent,
            worn.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{Vec3, World};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CircuitId, Command, JointOverrides, MeshKey, ObjectKey, PrimLod,
        RegionLocalObjectId, ScopedObjectId, SculptData, SculptOrMeshKey, SlCommand, SlIdentity,
        Uuid, ViewerEffect, ViewerEffectData, ViewerEffectType, pcode,
    };
    use sl_viewer_settings::ViewerSettings;
    use sl_viewer_world_api::edit_selection::SelectionSet;
    use sl_viewer_world_api::{
        AvatarState, INITIAL_TREE_TIER, ObjectState, ShapeFingerprint, TrackedObject,
    };
    use sl_viewer_world_objects::objects::fixture_object;

    use super::{
        DEFAULT_UNDEFORM_ANIMATION, LocalSkeletonReset, PendingUndeform, ResetSkeleton,
        SETTING_UNDEFORM_ANIMATION, SkeletonOf, UndeformOwnAvatar, apply_skeleton_resets,
        play_undeform_animation, received_reset, register_settings, request_skeleton_resets,
        reset_effect, undeform_animation,
    };
    use crate::animations::AnimationPlayback;
    use crate::animesh::ControlAvatarState;
    use crate::body_physics::BodyPhysicsMotion;
    use crate::stop_animations::StopOwnAnimations;

    /// A boxed test error, so a test can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The own agent.
    fn own() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA1))
    }

    /// Another avatar.
    fn other() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xB2))
    }

    /// The other avatar's object, as the object mirror scopes it.
    const WEARER: ScopedObjectId = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(100));

    /// A mesh the other avatar wears.
    const WORN: ScopedObjectId = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(101));

    /// The mesh asset of [`WORN`].
    fn worn_mesh() -> Uuid {
        Uuid::from_u128(0x3E5)
    }

    /// The mesh asset of a body the other avatar has taken off.
    fn taken_off_mesh() -> Uuid {
        Uuid::from_u128(0x0FF)
    }

    /// A rig's overrides: one joint moved.
    fn rig() -> JointOverrides {
        let mut overrides = JointOverrides::default();
        overrides.set_position(3, Vec3::new(0.0, 0.0, 0.1));
        overrides
    }

    /// The object update of [`WORN`]: a mesh hanging off [`WEARER`].
    fn worn_update() -> sl_client_bevy::Object {
        let mut object = fixture_object(pcode::PRIMITIVE);
        object.local_id = WORN.id();
        object.parent_id = WEARER.id();
        object.extra.sculpt = Some(SculptData {
            texture: SculptOrMeshKey::Mesh(MeshKey::from(worn_mesh())),
            sculpt_type: 5,
        });
        object
    }

    /// [`WORN`] as the object mirror tracks it.
    fn worn_tracked(world: &mut World) -> TrackedObject {
        let object = worn_update();
        TrackedObject {
            entity: world.spawn_empty().id(),
            full_key: ObjectKey::from(Uuid::from_u128(0x0B1E)),
            geometry: world.spawn_empty().id(),
            shape: ShapeFingerprint::of(&object),
            parent: WEARER,
            is_root: false,
            parented: true,
            attachment_point: Some(1),
            attachment_item: None,
            owner_id: AgentKey::from(Uuid::nil()),
            update_flags: 0,
            click_action: 0,
            material: 0,
            extra: object.extra.clone(),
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

    /// A world where the other avatar wears [`WORN`] and still carries the
    /// overrides of a mesh body it has taken off, and both avatars have an
    /// appearance.
    fn world() -> World {
        let mut world = World::new();
        let tracked = worn_tracked(&mut world);
        let mut objects = ObjectState::default();
        let _replaced = objects.insert_tracked(WORN, tracked);
        let mut avatars = AvatarState::default();
        let _prior = avatars.by_scoped.insert(WEARER, other());
        avatars.track_object(&worn_update());
        avatars.record_joint_overrides(other(), worn_mesh(), rig());
        avatars.record_joint_overrides(other(), taken_off_mesh(), rig());
        let _other = avatars.appearances.insert(other(), vec![0; 4]);
        let _own = avatars.appearances.insert(own(), vec![0; 4]);
        avatars.appearance_dirty.clear();
        world.insert_resource(objects);
        world.insert_resource(avatars);
        world.insert_resource(SlIdentity {
            agent_id: Some(own()),
            ..SlIdentity::default()
        });
        world.init_resource::<AnimationPlayback>();
        world.init_resource::<BodyPhysicsMotion>();
        world.init_resource::<ControlAvatarState>();
        world.init_resource::<PendingUndeform>();
        world.init_resource::<Messages<ResetSkeleton>>();
        world.init_resource::<Messages<UndeformOwnAvatar>>();
        world.init_resource::<Messages<LocalSkeletonReset>>();
        world.init_resource::<Messages<StopOwnAnimations>>();
        world.init_resource::<Messages<SlCommand>>();
        world
    }

    /// The meshes whose overrides the other avatar carries, sorted.
    fn overridden_meshes(world: &World) -> Vec<Uuid> {
        let mut meshes: Vec<Uuid> = world
            .resource::<AvatarState>()
            .joint_overrides_by_mesh(other())
            .map(|per_mesh| per_mesh.keys().copied().collect())
            .unwrap_or_default();
        meshes.sort();
        meshes
    }

    /// Every command written, drained.
    fn commands(world: &mut World) -> Vec<Command> {
        world
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .map(|command| command.0)
            .collect()
    }

    /// An effect `agent` sent with `data`.
    fn effect(agent: AgentKey, data: ViewerEffectData) -> ViewerEffect {
        ViewerEffect {
            id: Uuid::from_u128(0xEF),
            agent_id: agent,
            effect_type: ViewerEffectType::ResetSkeleton,
            duration: 1.0,
            color: [0, 0, 0, 255],
            data,
        }
    }

    /// The own avatar's reset names the own avatar and carries the
    /// animations flag, with the reference's default duration and colour.
    #[test]
    fn the_own_reset_effect_names_the_own_avatar() {
        let sent = reset_effect(own(), true);
        assert_eq!(sent.agent_id, own());
        assert_eq!(sent.effect_type, ViewerEffectType::ResetSkeleton);
        assert_eq!((sent.duration, sent.color), (1.0, [0, 0, 0, 255]));
        assert_eq!(
            sent.data,
            ViewerEffectData::ResetSkeleton {
                target: Some(ObjectKey::from(own().uuid())),
                reset_animations: true,
                reserved_flags: 0,
            }
        );
    }

    /// A reset effect resets the sender's own skeleton — named, or by the nil
    /// target — and nobody else's; an echo of our own is ignored, and an
    /// effect of another type is not a reset.
    #[test]
    fn only_an_avatar_resets_its_own_skeleton() {
        let named = effect(
            other(),
            ViewerEffectData::ResetSkeleton {
                target: Some(ObjectKey::from(other().uuid())),
                reset_animations: true,
                reserved_flags: 0,
            },
        );
        assert_eq!(received_reset(&named, Some(own())), Some((other(), true)));
        let unnamed = effect(
            other(),
            ViewerEffectData::ResetSkeleton {
                target: None,
                reset_animations: false,
                reserved_flags: 0b10,
            },
        );
        assert_eq!(
            received_reset(&unnamed, Some(own())),
            Some((other(), false))
        );
        let someone_else = effect(
            other(),
            ViewerEffectData::ResetSkeleton {
                target: Some(ObjectKey::from(own().uuid())),
                reset_animations: true,
                reserved_flags: 0,
            },
        );
        assert_eq!(received_reset(&someone_else, Some(own())), None);
        let echo = effect(
            own(),
            ViewerEffectData::ResetSkeleton {
                target: None,
                reset_animations: true,
                reserved_flags: 0,
            },
        );
        assert_eq!(received_reset(&echo, Some(own())), None);
        let mut short = named;
        short.data = ViewerEffectData::Raw(vec![1, 2, 3]);
        assert_eq!(received_reset(&short, Some(own())), None);
    }

    /// Undeform plays Firestorm's pose by default, the setting's animation
    /// when it names one, and none when it names nothing.
    #[test]
    fn undeform_plays_the_configured_pose() {
        assert_eq!(undeform_animation(None), Some(DEFAULT_UNDEFORM_ANIMATION));
        let mut settings = ViewerSettings::declared_for_test(&[register_settings]);
        assert_eq!(
            undeform_animation(Some(&settings)),
            Some(DEFAULT_UNDEFORM_ANIMATION)
        );
        let pose = Uuid::from_u128(0x90_5E);
        settings.set(
            sl_settings::Scope::Global,
            SETTING_UNDEFORM_ANIMATION,
            sl_settings::SettingValue::String(pose.to_string()),
        );
        assert_eq!(undeform_animation(Some(&settings)), Some(pose));
        settings.set(
            sl_settings::Scope::Global,
            SETTING_UNDEFORM_ANIMATION,
            sl_settings::SettingValue::String("none".to_owned()),
        );
        assert_eq!(undeform_animation(Some(&settings)), None);
    }

    /// A reset keeps the overrides of the meshes still worn, drops those of
    /// one taken off, and re-applies the appearance; another avatar's
    /// animations are not stopped through the own avatar's stop.
    #[test]
    fn a_reset_drops_the_overrides_of_a_mesh_taken_off() -> Result<(), TestError> {
        let mut world = world();
        assert_eq!(
            overridden_meshes(&world),
            vec![taken_off_mesh(), worn_mesh()]
        );
        world.write_message(LocalSkeletonReset {
            of: SkeletonOf::Avatar(other()),
            animations: true,
        });
        world
            .run_system_once(apply_skeleton_resets)
            .map_err(|error| error.to_string())?;
        assert_eq!(overridden_meshes(&world), vec![worn_mesh()]);
        assert!(
            world
                .resource::<AvatarState>()
                .appearance_dirty
                .contains(&other())
        );
        assert_eq!(
            world
                .resource_mut::<Messages<StopOwnAnimations>>()
                .drain()
                .count(),
            0
        );
        Ok(())
    }

    /// An avatar no appearance has arrived for is left as it is, as the
    /// reference's `resetSkeleton` refuses it.
    #[test]
    fn an_avatar_without_an_appearance_is_not_reset() -> Result<(), TestError> {
        let mut world = world();
        let _gone = world
            .resource_mut::<AvatarState>()
            .appearances
            .remove(&other());
        world.write_message(LocalSkeletonReset {
            of: SkeletonOf::Avatar(other()),
            animations: false,
        });
        world
            .run_system_once(apply_skeleton_resets)
            .map_err(|error| error.to_string())?;
        assert_eq!(
            overridden_meshes(&world),
            vec![taken_off_mesh(), worn_mesh()]
        );
        assert!(world.resource::<AvatarState>().appearance_dirty.is_empty());
        Ok(())
    }

    /// The own avatar's reset with animations stops them as Stop Avatar
    /// Animations does, without revoking; without animations it does not.
    #[test]
    fn the_own_reset_with_animations_stops_them() -> Result<(), TestError> {
        let mut world = world();
        for animations in [false, true] {
            world.write_message(LocalSkeletonReset {
                of: SkeletonOf::Avatar(own()),
                animations,
            });
        }
        world
            .run_system_once(apply_skeleton_resets)
            .map_err(|error| error.to_string())?;
        let stops: Vec<StopOwnAnimations> = world
            .resource_mut::<Messages<StopOwnAnimations>>()
            .drain()
            .collect();
        assert_eq!(stops, vec![StopOwnAnimations { revoke: false }]);
        Ok(())
    }

    /// The own avatar's reset is announced to other viewers in one effect;
    /// another avatar's stays in this viewer. Both are applied here, and the
    /// top menu's reset with nothing selected is the own avatar's.
    #[test]
    fn only_the_own_reset_is_announced() -> Result<(), TestError> {
        let mut world = world();
        world.write_message(ResetSkeleton {
            of: SkeletonOf::Avatar(other()),
            animations: false,
        });
        world.write_message(ResetSkeleton {
            of: SkeletonOf::SelectedOrOwn,
            animations: true,
        });
        world
            .run_system_once(request_skeleton_resets)
            .map_err(|error| error.to_string())?;
        let sent = commands(&mut world);
        assert_eq!(sent.len(), 1);
        let Some(Command::ViewerEffect(effects)) = sent.first() else {
            return Err("the own reset sent no ViewerEffect".into());
        };
        assert_eq!(
            effects
                .iter()
                .map(|sent| sent.data.clone())
                .collect::<Vec<_>>(),
            vec![ViewerEffectData::ResetSkeleton {
                target: Some(ObjectKey::from(own().uuid())),
                reset_animations: true,
                reserved_flags: 0,
            }]
        );
        let local: Vec<LocalSkeletonReset> = world
            .resource_mut::<Messages<LocalSkeletonReset>>()
            .drain()
            .collect();
        assert_eq!(
            local,
            vec![
                LocalSkeletonReset {
                    of: SkeletonOf::Avatar(other()),
                    animations: false,
                },
                LocalSkeletonReset {
                    of: SkeletonOf::Avatar(own()),
                    animations: true,
                },
            ]
        );
        Ok(())
    }

    /// With an attachment selected, the top menu's reset is its wearer's,
    /// and is not announced.
    #[test]
    fn a_selected_attachment_resets_its_wearer() -> Result<(), TestError> {
        let mut world = world();
        let entity = world.spawn_empty().id();
        let mut selection = SelectionSet::default();
        selection.insert(WORN, ObjectKey::from(Uuid::from_u128(0x0B1E)), entity);
        world.insert_resource(selection);
        world.write_message(ResetSkeleton {
            of: SkeletonOf::SelectedOrOwn,
            animations: false,
        });
        world
            .run_system_once(request_skeleton_resets)
            .map_err(|error| error.to_string())?;
        assert_eq!(commands(&mut world).len(), 0);
        let local: Vec<LocalSkeletonReset> = world
            .resource_mut::<Messages<LocalSkeletonReset>>()
            .drain()
            .collect();
        assert_eq!(
            local,
            vec![LocalSkeletonReset {
                of: SkeletonOf::Avatar(other()),
                animations: false,
            }]
        );
        Ok(())
    }

    /// Undeform resets the own skeleton with its animations, here only, and
    /// plays the pose once the stop is out.
    #[test]
    fn undeform_resets_and_then_plays_the_pose() -> Result<(), TestError> {
        let mut world = world();
        world.write_message(UndeformOwnAvatar);
        world
            .run_system_once(request_skeleton_resets)
            .map_err(|error| error.to_string())?;
        assert_eq!(commands(&mut world).len(), 0, "no effect is sent");
        let local: Vec<LocalSkeletonReset> = world
            .resource_mut::<Messages<LocalSkeletonReset>>()
            .drain()
            .collect();
        assert_eq!(
            local,
            vec![LocalSkeletonReset {
                of: SkeletonOf::Avatar(own()),
                animations: true,
            }]
        );
        world
            .run_system_once(play_undeform_animation)
            .map_err(|error| error.to_string())?;
        let played: Vec<Uuid> = commands(&mut world)
            .into_iter()
            .filter_map(|command| match command {
                Command::PlayAnimation(animation) => Some(animation.uuid()),
                _other => None,
            })
            .collect();
        assert_eq!(played, vec![DEFAULT_UNDEFORM_ANIMATION]);
        world
            .run_system_once(play_undeform_animation)
            .map_err(|error| error.to_string())?;
        assert_eq!(commands(&mut world).len(), 0, "the pose plays once");
        Ok(())
    }
}
