//! Worn rigged attachments and animesh control avatars: the object-layer
//! geometry that only means anything against an avatar's skeleton.
//!
//! An attachment in Second Life *is* an object — it arrives in the same object
//! stream, holds the same `TrackedObject` record and the same deferred
//! [`PendingGeometry`] — but where it goes and how it is skinned are avatar
//! facts, so binding it needs the wearer's spawned skeleton ([`AvatarBody`]),
//! the bake-on-mesh face materials (`BomFace`) and the GPU skinning slot
//! (`gpu_avatars::GpuSkinBinding`). That is the whole
//! reason this module is separate from [`sl_viewer_world_objects::objects`]: the object layer
//! builds prims without ever naming an avatar, and everything that could not
//! hold to that rule lives here instead.
//!
//! Three things happen here, in the order the wire makes them possible:
//!
//! - [`adopt_pending_attachments`] parents a tracked attachment to its wearer's
//!   attachment-point node (or routes a HUD attachment onto the screen-space HUD
//!   layer), once that avatar's skeleton exists.
//! - [`apply_rigged_attachments`] binds a worn *rigged* mesh — one whose vertices
//!   are weighted to joint names rather than seated at a point — to the wearer's
//!   skeleton instance, spawning its skinned submeshes.
//! - `spawn_animesh_control_avatars` / `prune_control_avatars` give a rigged
//!   *object* (animesh) its own control avatar to be posed against, and reap it
//!   when the object goes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::app::Propagate;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, DecodedMesh, JointOverrides, MeshKey, MeshSkin, ObjectKey, PrimFaceId,
    ScopedObjectId, SlIdentity, TextureFace, TextureKey, Uuid, avatar_texture,
    decode_texture_entry, rigged_inverse_bindposes, texture_face_uv_transform, to_bevy_rigged_mesh,
};

use crate::animesh::{ControlAvatarState, animesh_root};
use crate::avatars::{AvatarBody, BomFace, bom_face_material, log_avatar_faces_enabled};
use sl_viewer_kit::face_material::FaceMaterial;
use sl_viewer_kit::geometry_cache::GeometryCache;
use sl_viewer_world_api::{
    AVATAR_BOOST_PRIORITY, AvatarPickTarget, AvatarState, DecodedTextures, HUD_RENDER_LAYER,
    HudState, ObjectState, is_hud_point,
};
use sl_viewer_world_objects::asset_budget::MeshUploadBudget;
use sl_viewer_world_objects::meshes::MeshManager;
use sl_viewer_world_objects::objects::{
    ForcedFaceTexture, ObjectCategory, PendingBuilds, PendingDecodedMeshes, PendingGeometry,
    PrimFaceEntity, SceneObject, WornPickTarget, drawn_face,
};
use sl_viewer_world_objects::textures::{
    FaceStores, PrimTextures, TextureAlpha, TextureManager, face_material,
};

/// Parent every tracked attachment that is not yet parented to its avatar's
/// attachment-point node (P16.1/P16.2), so it follows the posed skeleton at the
/// stored local offset rather than sitting at a fixed world offset — or, for one
/// worn on a HUD point, route it out of the world scene onto the screen-space HUD
/// layer (P35.1).
///
/// Attachments arrive in the same object stream as everything else but hang off a
/// **pcode-47 avatar** (not a prim linkset), so `apply_object` holds them
/// parentless and this system — running after the avatars (and their skeleton
/// instances) are spawned — resolves each one's target from the avatar's rigged
/// body: its raw attachment-point id maps to that avatar's attachment-point node
/// entity (`AvatarState::attachment_point_entity`), a child of the skeleton
/// joint carrying the fixed `avatar_lad.xml` offset (P16.2), onto which the
/// object's own local transform composes. An attachment whose avatar / point node
/// is not present yet (a sphere-only avatar, or the avatar simply not spawned yet)
/// stays pending and is retried on a later frame.
///
/// When no `--viewer-assets` avatar body is loaded the avatars are placeholder
/// spheres with no skeleton, so an attachment instead falls back to the avatar's
/// own object entity (its previous, position-only parent) so it at least tracks
/// the avatar's location.
///
/// A **HUD** attachment (`is_hud_point`) takes neither path: its point hangs off
/// the reference viewer's `mScreen` pseudo-joint, not the skeleton, so it is
/// parented to the [`HudState`] node for its point — the screen-space subtree
/// (P35.1) — and only when the wearer is the agent itself. Another avatar's HUD
/// attachment is hidden instead: `LLVOAvatar::initAttachmentPoints` creates the
/// HUD joints for `isSelf()` alone, so there such an object never attaches and
/// never renders, and it must not become world geometry here either. Both are
/// terminal: the object is marked parented (routed) and not retried.
pub fn adopt_pending_attachments(
    mut state: ResMut<ObjectState>,
    avatars: Res<AvatarState>,
    body: Option<Res<AvatarBody>>,
    hud: Res<HudState>,
    identity: Res<SlIdentity>,
    mut skips: ResMut<AttachmentAdoptSkipLog>,
    mut commands: Commands,
) {
    // The rigid half of the `SL_VIEWER_LOG_ATTACHMENT_BIND=1` trace: a worn
    // prim that never reaches its wearer's joint is invisible in exactly the
    // way a missing rigged mesh is (roadmap
    // viewer-prim-attachment-worn-but-not-rendered), and nothing said why.
    let trace = log_attachment_bind_enabled();
    // Snapshot the pending attachments first so the target lookup can read
    // `state.objects()` immutably (for the sphere-mode fallback) before the
    // `parented` flag is set.
    let pending: Vec<(ScopedObjectId, Entity, u8, ScopedObjectId)> = state
        .objects()
        .iter()
        .filter_map(|(&scoped, tracked)| {
            let point_id = tracked.attachment_point?;
            (!tracked.parented).then_some((scoped, tracked.entity, point_id, tracked.parent))
        })
        .collect();
    for (scoped, entity, point_id, avatar) in pending {
        if is_hud_point(point_id) {
            // The wearer's agent id, needed to tell our own HUD from someone else's.
            // An attachment can arrive before the avatar object it hangs off, so an
            // unresolved wearer is retried next frame rather than taken for a
            // stranger's (which would hide our own HUD for the whole session).
            let Some(agent) = avatars.agent_of(avatar) else {
                if trace && skips.changed(scoped, "HUD: wearer avatar not tracked") {
                    info!(
                        "HUD attachment {scoped} (point {point_id}) not yet routed: no avatar \
                         tracked under {avatar} — its object update has not arrived"
                    );
                }
                continue;
            };
            let own = identity.agent_id == Some(agent);
            let routed = route_hud_attachment(
                &mut state,
                scoped,
                entity,
                point_id,
                own,
                &hud,
                &mut commands,
            );
            skips.seated(scoped);
            if trace {
                match routed {
                    Some(node) => info!(
                        "HUD attachment {scoped} routed to HUD point {point_id} \
                         (screen node {node})"
                    ),
                    None => info!(
                        "HUD attachment {scoped} (point {point_id}) hidden: {}",
                        if own {
                            "no HUD screen node for this point"
                        } else {
                            "not the agent's own"
                        }
                    ),
                }
            }
            continue;
        }
        let target = match body.as_deref() {
            // Rigged body: parent to the avatar's attachment-point node, which sits
            // at the stored `avatar_lad.xml` offset from its skeleton joint, so the
            // attachment's own local transform seats it correctly (P16.1/P16.2).
            Some(_body) => avatars.attachment_point_entity(avatar, point_id),
            // Sphere-only avatars (no assets): fall back to the avatar's object
            // entity so the attachment at least follows its position.
            None => state.objects().get(&avatar).map(|tracked| tracked.entity),
        };
        if let Some(target) = target {
            commands.entity(entity).insert(ChildOf(target));
            if let Some(mut tracked) = state.tracked_mut(&scoped) {
                tracked.parented = true;
            }
            skips.seated(scoped);
            if trace {
                info!(
                    "attachment {scoped} seated on point {point_id} of avatar {avatar} \
                     (target {target})"
                );
            }
            debug!("parented attachment {scoped} (point {point_id}) to avatar {avatar} joint");
        } else if trace {
            note_unseated(
                &mut skips,
                &avatars,
                body.is_some(),
                scoped,
                point_id,
                avatar,
            );
        }
    }
}

/// Log, once per reason-change, why [`adopt_pending_attachments`] could not seat
/// the worn attachment `scoped` (worn on `point_id`, hanging off the avatar
/// object `avatar`) on its wearer's attachment-point node — the rigid
/// counterpart of the rigged bind's stall trace, gated by the same
/// `SL_VIEWER_LOG_ATTACHMENT_BIND=1`.
///
/// The three stalls it tells apart are the three ways the target lookup can come
/// back empty: the wearer's avatar object is not tracked at all, it is tracked
/// but has no body (so no point nodes), or it has a body whose point table does
/// not carry this point — the last one names the points it *does* carry, since a
/// point that resolves no skeleton joint is silently absent from that table.
fn note_unseated(
    skips: &mut AttachmentAdoptSkipLog,
    avatars: &AvatarState,
    has_body: bool,
    scoped: ScopedObjectId,
    point_id: u8,
    avatar: ScopedObjectId,
) {
    let Some(agent) = avatars.agent_of(avatar) else {
        if skips.changed(scoped, "wearer avatar not tracked") {
            info!(
                "attachment {scoped} (point {point_id}) not yet seated: no avatar tracked under \
                 {avatar} — its object update has not arrived"
            );
        }
        return;
    };
    if !has_body {
        if skips.changed(scoped, "no avatar assets and no wearer object") {
            info!(
                "attachment {scoped} (point {point_id}) not yet seated: sphere-mode wearer \
                 {agent} has no tracked object entity to follow"
            );
        }
        return;
    }
    if skips.changed(scoped, "wearer body has no node for this point") {
        let mut points: Vec<u8> = avatars
            .attachment_nodes_of(agent)
            .map(|(point, _node)| point)
            .collect();
        points.sort_unstable();
        info!(
            "attachment {scoped} not yet seated: wearer {agent}'s body has no attachment-point \
             node for point {point_id}; it has {} node(s): {points:?}",
            points.len()
        );
    }
}

/// Route one attachment worn on a HUD point (P35.1): parent the agent's **own**
/// HUD to the screen node for its point, and hide anyone else's (or any HUD at
/// all when the run has no avatar assets, so no HUD screen was spawned).
///
/// Either way the object leaves the world scene — a HUD's local transform is
/// relative to the screen, so left in the world it would sit as loose geometry at
/// the region origin, which is exactly what it did before this phase. Both
/// outcomes are terminal, so the caller marks it routed and stops retrying.
///
/// Returns the screen node it was parented to, or `None` when it was hidden
/// instead, so the caller can trace which of the two happened without this
/// having to know whether the trace is on.
fn route_hud_attachment(
    state: &mut ObjectState,
    scoped: ScopedObjectId,
    entity: Entity,
    point_id: u8,
    own: bool,
    hud: &HudState,
    commands: &mut Commands,
) -> Option<Entity> {
    let routed = hud.point_entity(point_id).filter(|_node| own);
    match routed {
        Some(node) => {
            // Override the world-geometry probe layers this object got at spawn
            // with the HUD layer, so the HUD subtree renders on the HUD camera
            // (not the world / probe cameras) — a child's own `Propagate` wins
            // over the HUD screen's propagation, so it must be set explicitly.
            commands.entity(entity).insert((
                ChildOf(node),
                Propagate(RenderLayers::layer(HUD_RENDER_LAYER)),
            ));
            debug!("routed own HUD attachment {scoped} to HUD point {point_id}");
        }
        None => {
            commands.entity(entity).insert(Visibility::Hidden);
            debug!(
                "hid HUD attachment {scoped} (point {point_id}): {}",
                if own {
                    "no HUD screen (no avatar assets)"
                } else {
                    "not the agent's own"
                }
            );
        }
    }
    if let Some(mut tracked) = state.tracked_mut(&scoped) {
        tracked.parented = true;
    }
    routed
}

/// Whether the worn-attachment bind trace is enabled
/// (`SL_VIEWER_LOG_ATTACHMENT_BIND=1`): logs, once per reason-change, why each
/// worn rigged attachment is not yet bound, so an attachment that never binds
/// (boots / hair missing while the rest of the avatar draws — roadmap
/// viewer-mesh-hair-not-rendering) reveals *which* stall it is stuck on — the
/// mesh not decoding, an in-flight LOD upgrade, an unresolved wearer, or the
/// wearer's body not spawned — instead of retrying silently every frame.
///
/// The same switch turns on the object layer's arrival line and this module's
/// seating trace; it is read from the shared world crate so all three stages of
/// a worn object's journey light up together.
pub(crate) use sl_viewer_world_api::log_attachment_bind_enabled;

/// Diagnostic state for `log_attachment_bind_enabled`: the last-logged
/// not-yet-bound reason per worn rigged attachment, so [`apply_rigged_attachments`]
/// logs a stuck attachment's reason once per change rather than every frame, and
/// re-logs when the reason advances (progress) or clears when it finally binds.
#[derive(Debug, Resource, Default)]
pub struct RiggedBindSkipLog(HashMap<ScopedObjectId, &'static str>);

impl RiggedBindSkipLog {
    /// Record `reason` as `scoped`'s current not-yet-bound reason, returning
    /// `true` when it changed since last time — so a caller that wants to log
    /// something richer than [`note`](Self::note) still fires exactly once per
    /// reason-change.
    fn changed(&mut self, scoped: ScopedObjectId, reason: &'static str) -> bool {
        self.0.insert(scoped, reason) != Some(reason)
    }

    /// Note that `scoped` is still unbound for `reason`, logging it only when the
    /// reason changed since last time (the caller has already checked the trace is
    /// enabled).
    fn note(&mut self, scoped: ScopedObjectId, reason: &'static str) {
        if self.changed(scoped, reason) {
            info!("rigged attachment {scoped} not yet bound: {reason}");
        }
    }

    /// Forget `scoped`'s stall reason — it bound (or is gone), so a later
    /// re-attach traces afresh.
    fn bound(&mut self, scoped: ScopedObjectId) {
        let _prev = self.0.remove(&scoped);
    }
}

impl sl_viewer_world_api::world_scoped::WorldScoped for RiggedBindSkipLog {
    /// Forget every stall reason. The keys are region-local ids the departed
    /// region's local-id space owns, and an attachment that never bound never
    /// reached `RiggedBindSkipLog::bound` to be removed — so without
    /// this the map only ever grew.
    fn purge_world(
        &mut self,
        _purge: sl_viewer_world_api::world_scoped::WorldPurge,
        _commands: &mut Commands,
    ) {
        self.0.clear();
    }
}

/// Diagnostic state for the **rigid** half of the same trace
/// (`log_attachment_bind_enabled`): the last-logged not-yet-seated reason per
/// worn attachment [`adopt_pending_attachments`] could not parent to its
/// wearer's attachment-point node. Separate from [`RiggedBindSkipLog`] on
/// purpose — the two systems look at the *same* object from different stages
/// (a worn rigged mesh is both parentless and unbound until it binds), so one
/// shared map would thrash between their two reasons every frame instead of
/// logging each once.
#[derive(Debug, Resource, Default)]
pub struct AttachmentAdoptSkipLog(HashMap<ScopedObjectId, &'static str>);

impl AttachmentAdoptSkipLog {
    /// Record `reason` as `scoped`'s current not-yet-seated reason, returning
    /// `true` when it changed since last time — so a caller logging something
    /// richer than the bare reason still fires exactly once per reason-change.
    fn changed(&mut self, scoped: ScopedObjectId, reason: &'static str) -> bool {
        self.0.insert(scoped, reason) != Some(reason)
    }

    /// Forget `scoped`'s stall reason — it was seated (or routed, or is gone),
    /// so a later re-attach traces afresh.
    fn seated(&mut self, scoped: ScopedObjectId) {
        let _prev = self.0.remove(&scoped);
    }
}

impl sl_viewer_world_api::world_scoped::WorldScoped for AttachmentAdoptSkipLog {
    /// Forget every stall reason, for the same reason
    /// [`RiggedBindSkipLog`] does: the keys belong to the departed region's
    /// local-id space, and an attachment that never seated never reached
    /// `AttachmentAdoptSkipLog::seated` to be removed.
    fn purge_world(
        &mut self,
        _purge: sl_viewer_world_api::world_scoped::WorldPurge,
        _commands: &mut Commands,
    ) {
        self.0.clear();
    }
}

/// One-word description of a tracked object's geometry-pending state, for the
/// wearer-walk terminus diagnostic (`log_attachment_bind_enabled`).
const fn pending_kind(pending: Option<&PendingGeometry>) -> &'static str {
    match pending {
        None => "built",
        Some(PendingGeometry::Mesh(_)) => "Mesh-pending",
        Some(PendingGeometry::Sculpt(_)) => "Sculpt-pending",
        Some(PendingGeometry::RiggedMesh(_)) => "RiggedMesh-pending",
    }
}

/// What a rigged mesh's linkset hangs off, which decides whether it is skinned
/// at all ([`rig_placement`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RigPlacement {
    /// Its chain ends at an ordinary in-world root: nothing is wearing it and
    /// nothing animates it, so it is drawn as the static mesh it is.
    InWorld,
    /// It is worn (its chain passes an attachment or reaches an avatar) or part
    /// of an animated object: it is skinned, by [`apply_rigged_attachments`].
    Bound,
    /// Its chain breaks at an object that has not arrived (or cannot be
    /// classified yet). Nothing is decided on that: an attachment whose root
    /// update was lost looks exactly like this until the root turns up.
    Unresolved,
}

/// Where the rigged mesh `scoped` belongs, by walking its linkset up through
/// `state` — the reference's `rigged = !is_animated && skinInfo &&
/// isAttachment()` (`LLVolumeGeometryManager::rebuildGeom`), asked of the
/// object layer's records. `is_avatar` answers whether an object entity is an
/// avatar, or `None` when it cannot tell yet.
///
/// The walk stops at the first object that settles it: an **animated** one or
/// an **attachment** binds the mesh, and so does reaching an **avatar** (an
/// attachment root's parent) even when the attachment point has not been read.
/// Only a root that is none of those — a linkset standing in the world — makes
/// it [`InWorld`](RigPlacement::InWorld).
pub(crate) fn rig_placement(
    state: &ObjectState,
    scoped: ScopedObjectId,
    is_avatar: impl Fn(Entity) -> Option<bool>,
) -> RigPlacement {
    let mut current = scoped;
    for _ in 0..crate::animesh::MAX_LINKSET_DEPTH {
        let Some(tracked) = state.objects().get(&current) else {
            return RigPlacement::Unresolved;
        };
        if tracked.animated || tracked.attachment_point.is_some() {
            return RigPlacement::Bound;
        }
        match is_avatar(tracked.entity) {
            None => return RigPlacement::Unresolved,
            Some(true) => return RigPlacement::Bound,
            Some(false) => {}
        }
        if tracked.is_root {
            return RigPlacement::InWorld;
        }
        current = tracked.parent;
    }
    RigPlacement::Unresolved
}

/// Draw a rigged mesh nothing binds as the static mesh it is, and put it back
/// on the skinned bind once something does.
///
/// A mesh with a skin block is a rigged mesh, but the reference only skins one
/// that is worn or part of an animated object; a rigged mesh standing in the
/// world — rezzed from inventory, a vendor display, a creator's build — renders
/// as ordinary geometry there. This viewer instead parked every rigged mesh on
/// [`apply_rigged_attachments`], which looks for a wearer such an object never
/// has, so it never appeared, and its every retry logged as a wearer that would
/// not resolve (the 255 "stuck attachments" of one content-heavy aditi region).
///
/// Each frame, for every rigged build still pending whose linkset
/// `rig_placement` finds in the world, the build is handed back to
/// [`apply_object_meshes`](sl_viewer_world_objects::objects::apply_object_meshes) as a static one
/// (a mesh still upgrading to its finest block waits for it, since a rigged key
/// is never swapped to another level afterwards). And every rigged mesh built
/// that way whose linkset is now bound — ticked animated in the build floater,
/// or worn — is parked on the skinned bind again, its static faces despawned.
///
/// A rigged mesh already built **skinned** to an animated object is re-checked
/// (`reroute_skinned_rigged_meshes`): unlinked from its animated object into
/// the world (or its object no longer animated), it is built static; linked
/// into another animated object, it is bound again to that one. An
/// `Unresolved` chain changes nothing either way.
pub fn route_in_world_rigged_meshes(
    mut state: ResMut<ObjectState>,
    mut builds: PendingBuilds,
    scene: Query<&SceneObject>,
    mesh_manager: Res<MeshManager>,
    mut decoded: ResMut<PendingDecodedMeshes>,
    avatars: Res<AvatarState>,
    mut commands: Commands,
) {
    let is_avatar = |entity: Entity| {
        scene
            .get(entity)
            .ok()
            .map(|object| object.category == ObjectCategory::Avatar)
    };
    let pending =
        builds.scoped_pending_on(|pending| matches!(pending, PendingGeometry::RiggedMesh(_)));
    for (scoped, entity) in pending {
        let Some(PendingGeometry::RiggedMesh(build)) = builds.pending(entity) else {
            continue;
        };
        if mesh_manager.lod_change_inflight(build.key())
            || rig_placement(&state, scoped, is_avatar) != RigPlacement::InWorld
        {
            continue;
        }
        if let Some(key) = builds.build_rigged_in_world(entity) {
            debug!("rigged mesh {key} on {scoped} stands in the world: building it static");
            decoded.requeue(key);
        }
    }
    for (scoped, entity) in builds.scoped_in_world_rigged() {
        if rig_placement(&state, scoped, is_avatar) != RigPlacement::Bound
            || !builds.rebind_in_world_rigged(entity)
        {
            continue;
        }
        debug!("rigged mesh on {scoped} is now worn or animated: skinning it");
        despawn_faces(&mut state, scoped, &mut commands);
    }
    reroute_skinned_rigged_meshes(
        &mut state,
        &mut builds,
        &avatars,
        &mut decoded,
        is_avatar,
        &mut commands,
    );
}

/// Despawn the faces `scoped` has drawn, ahead of a build that spawns its own.
fn despawn_faces(state: &mut ObjectState, scoped: ScopedObjectId, commands: &mut Commands) {
    if let Some(mut tracked) = state.tracked_mut(&scoped) {
        for face in tracked.face_entities.drain(..) {
            commands.entity(face).try_despawn();
        }
    }
}

/// The skeleton a bound rigged mesh `scoped` binds to now: its animated
/// object's control avatar, or else its wearer's. `None` when neither resolves
/// yet.
fn bind_slot(
    state: &ObjectState,
    avatars: &AvatarState,
    scoped: ScopedObjectId,
) -> Option<sl_viewer_world_api::PoseSlotKey> {
    if let Some((object, _entity)) = animesh_root(state, scoped) {
        return Some(sl_viewer_world_api::PoseSlotKey::Animesh(object));
    }
    avatars
        .wearer_of(scoped)
        .map(sl_viewer_world_api::PoseSlotKey::Avatar)
}

/// What a rigged mesh built skinned needs now that its linkset may have
/// changed ([`skinned_reroute`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkinnedReroute {
    /// Its linkset stands in the world: build it as the static mesh it is.
    Static,
    /// Its linkset binds it to another skeleton: bind it again, to that one.
    Rebind,
}

/// Whether the rigged mesh `scoped`, built skinned to the skeleton of `slot`,
/// must be built again — the reference's drawable rebuild on a link change
/// (`LLVOVolume::setParent`, `unlinkControlAvatar`). `None` while it still
/// binds there, or while its chain cannot be read.
///
/// Unlinked from its animated object into the world, or left in an object no
/// longer animated, it is drawn static, as `rebuildGeom` draws a rigged mesh
/// neither worn nor animated. Linked into another animated object, it is bound
/// to that one's control avatar.
///
/// Only a mesh bound to a **control avatar** is re-checked. A worn one cannot
/// change linkset in place — attachments cannot be linked or unlinked, and a
/// detach or drop arrives as a removal and a fresh object — and re-walking
/// every worn part of a crowd's mesh bodies each frame would cost thousands of
/// lookups for nothing.
fn skinned_reroute(
    state: &ObjectState,
    avatars: &AvatarState,
    scoped: ScopedObjectId,
    slot: sl_viewer_world_api::PoseSlotKey,
    is_avatar: impl Fn(Entity) -> Option<bool>,
) -> Option<SkinnedReroute> {
    if !matches!(slot, sl_viewer_world_api::PoseSlotKey::Animesh(_)) {
        return None;
    }
    match rig_placement(state, scoped, is_avatar) {
        RigPlacement::Unresolved => None,
        RigPlacement::InWorld => Some(SkinnedReroute::Static),
        RigPlacement::Bound => bind_slot(state, avatars, scoped)
            .filter(|&now| now != slot)
            .map(|_now| SkinnedReroute::Rebind),
    }
}

/// Build every skinned rigged mesh again that [`skinned_reroute`] says must
/// be: to the static mesh path, or parked on the skinned bind again, which
/// binds it to its new skeleton this same frame. Either way its skinned faces
/// go; its joint overrides leave the old control avatar with the part in
/// [`prune_control_avatars`].
fn reroute_skinned_rigged_meshes(
    state: &mut ObjectState,
    builds: &mut PendingBuilds,
    avatars: &AvatarState,
    decoded: &mut PendingDecodedMeshes,
    is_avatar: impl Fn(Entity) -> Option<bool> + Copy,
    commands: &mut Commands,
) {
    for (scoped, entity, slot) in builds.scoped_skinned() {
        match skinned_reroute(state, avatars, scoped, slot, is_avatar) {
            None => continue,
            Some(SkinnedReroute::Static) => {
                let Some(key) = builds.build_skinned_in_world(entity) else {
                    continue;
                };
                debug!(
                    "skinned rigged mesh {key} on {scoped} now stands in the world: \
                     building it static"
                );
                decoded.requeue(key);
            }
            Some(SkinnedReroute::Rebind) => {
                if !builds.rebind_skinned(entity) {
                    continue;
                }
                debug!("skinned rigged mesh on {scoped} left {slot:?}: binding it again");
            }
        }
        despawn_faces(state, scoped, commands);
    }
}

/// The three world mirrors a skinned bind updates, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the object model the
/// attachment and its linkset are read from, the avatar mirror a worn rig's
/// wearer and joint overrides are recorded against, and the animesh control
/// avatars a non-worn rig drives instead.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct RiggedMirrors<'w> {
    /// The object model: the attachment, its linkset and its build state.
    state: ResMut<'w, ObjectState>,
    /// The avatar mirror: wearers, body roots and per-wearer joint overrides.
    avatars: ResMut<'w, AvatarState>,
    /// The animesh control avatars a non-worn rigged mesh drives.
    control: ResMut<'w, ControlAvatarState>,
    /// The run's debug avatar knobs: whether the joint overrides (R1) reach
    /// the skeleton at all.
    overrides: Res<'w, crate::avatar_overrides::AvatarOverrides>,
    /// Who this viewer is, so its own worn meshes build ahead of a crowd's.
    identity: Option<Res<'w, SlIdentity>>,
}

/// `pending` with the items `is_own` accepts moved to the front, each marked
/// with that answer, the order inside either group kept.
fn own_wearer_first<T>(pending: Vec<T>, is_own: impl Fn(&T) -> bool) -> Vec<(T, bool)> {
    let (own, others): (Vec<T>, Vec<T>) = pending.into_iter().partition(|item| is_own(item));
    own.into_iter()
        .map(|item| (item, true))
        .chain(others.into_iter().map(|item| (item, false)))
        .collect()
}

/// The stores a skinned attachment build spawns and writes through, bundled as
/// one [`SystemParam`](bevy::ecs::system::SystemParam): the mesh and bindpose
/// stores the rig is uploaded into, the four stores a face's material is
/// composed through, the tessellation cache, and the commands that spawn the
/// submeshes.
#[expect(
    missing_debug_implementations,
    reason = "the asset stores here are Bevy `Assets<T>` collections, none of which implements \
              Debug; a hand-written impl could only print the field names"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct RiggedStores<'w, 's> {
    /// What spawns the submesh entities.
    commands: Commands<'w, 's>,
    /// The mesh store the skinned geometry is uploaded into.
    meshes: ResMut<'w, Assets<Mesh>>,
    /// The inverse-bindpose sets a skinned draw needs.
    bindposes: ResMut<'w, Assets<SkinnedMeshInverseBindposes>>,
    /// The face materials written.
    materials: ResMut<'w, Assets<FaceMaterial>>,
    /// The fetch / priority side of the texture pipeline.
    manager: ResMut<'w, TextureManager>,
    /// The decoded textures a face's alpha is read from.
    store: Res<'w, DecodedTextures>,
    /// The per-prim texture bookkeeping.
    prim_textures: ResMut<'w, PrimTextures>,
    /// The cross-object tessellation cache.
    cache: ResMut<'w, GeometryCache>,
    /// Where a rigged face's legacy material is registered.
    legacy: ResMut<'w, sl_viewer_world_objects::legacy_materials::LegacyMaterialManager>,
    /// Which faces of an object carry a PBR material, which supersedes a legacy one.
    render_materials:
        Query<'w, 's, &'static sl_viewer_world_objects::materials::ObjectRenderMaterials>,
    /// The texture `@setcam_textures` draws an unworn animesh's faces with.
    overrides: Option<Res<'w, sl_viewer_world_api::rlv::RlvRenderOverrides>>,
}

/// Bind every worn rigged mesh attachment whose skeleton instance is now
/// available (P17.2): for each object holding a `PendingGeometry::RiggedMesh`,
/// resolve the wearer avatar's skeleton-instance joint entities and spawn the
/// mesh's skinned submeshes bound to them, so the mesh deforms with the avatar
/// rather than sitting rigidly at an attachment point.
///
/// A rigged mesh's build is deferred here (rather than in
/// [`apply_object_meshes`](sl_viewer_world_objects::objects::apply_object_meshes))
/// because it needs the wearer's spawned skeleton — which can arrive before or
/// after the mesh decodes. The pending build is retried each frame until the
/// avatar's rigged body (`AvatarState::is_rigged`) is present; an avatar
/// with no rigged body (a sphere-only, no-`--viewer-assets` run) never resolves,
/// so the mesh simply stays unbuilt there. Each rig joint name is mapped to the
/// avatar's matching skeleton joint entity (`AvatarBody::joint_index`), falling
/// back to the pelvis for a name the skeleton lacks (the reference viewer's
/// unknown-joint fallback). The object is marked parented so
/// [`adopt_pending_attachments`] does not also pin it to a rigid
/// attachment-point node.
///
/// Budgeted: skinned builds spend from the shared [`MeshUploadBudget`], so
/// a crowd's rigged bodies bind over several frames; the not-yet-built rest
/// stays pending and is re-collected next frame (the cheap not-ready retries
/// — skeleton or finest LOD still loading — are free, as before).
pub fn apply_rigged_attachments(
    mut mirrors: RiggedMirrors,
    mut builds: PendingBuilds,
    body: Option<Res<AvatarBody>>,
    mesh_manager: Res<MeshManager>,
    mut budget: ResMut<MeshUploadBudget>,
    mut stores: RiggedStores,
    mut skip_log: ResMut<RiggedBindSkipLog>,
) {
    // The worn-attachment bind trace (off unless SL_VIEWER_LOG_ATTACHMENT_BIND=1),
    // read once so the per-object skips below cost nothing in the normal case.
    let trace = log_attachment_bind_enabled();
    // Without loaded avatar assets there are no rigged bodies to bind to.
    let Some(body) = body else {
        return;
    };
    // Snapshot the objects whose rigged build is pending, so the per-object reads
    // below can borrow `builds` immutably before the final update.
    let pending =
        builds.scoped_pending_on(|pending| matches!(pending, PendingGeometry::RiggedMesh(_)));
    // The own outfit goes first and is not held to the budget: the systems
    // ahead of this one can spend all of it for as long as a busy region
    // streams in, and a mesh-body wearer's base body is hidden, so until these
    // build the own avatar is not drawn at all.
    let own_agent = mirrors
        .identity
        .as_ref()
        .and_then(|identity| identity.agent_id);
    let pending = own_wearer_first(pending, |&(scoped, _entity)| {
        own_agent.is_some() && mirrors.avatars.wearer_of(scoped) == own_agent
    });
    for ((scoped, entity), own) in pending {
        // A skinned build is among the heaviest per-object costs (submesh
        // meshes + inverse bindposes + skeleton binding); spend from the
        // shared decode-apply budget so a crowd's worth of rigged bodies
        // binds over several frames. The unbuilt rest stays pending and is
        // re-collected next frame.
        if budget.remaining == 0 && !own {
            break;
        }
        if !mirrors.state.objects().contains_key(&scoped) {
            continue;
        }
        let Some(PendingGeometry::RiggedMesh(build)) = builds.pending(entity) else {
            continue;
        };
        let key = build.key();
        // A rigged mesh that started on the managed coarse-LOD path (an animesh, or
        // an attachment whose worn status resolved late) is being upgraded to the
        // finest block asynchronously (`upgrade_to_finest`). Building now would bind
        // the coarse geometry, and a rigged mesh is not on the LOD-swap rebuild path
        // (`apply_object_meshes`), so it would stay frozen at that block — an animesh
        // rendered from its few-vertex coarsest LOD (P29). Wait for the finest decode.
        if mesh_manager.lod_change_inflight(key) {
            if trace {
                skip_log.note(scoped, "finest-LOD upgrade in flight");
            }
            continue;
        }
        // Resolve the skeleton this rigged mesh binds to: an animated object
        // (animesh) drives its OWN control-avatar skeleton (P29), spawned on demand
        // as a child of the linkset root; every other rigged mesh binds to the
        // wearer avatar it hangs off. The `bind_agent` (the wearer, keying its baked
        // textures for a bake-on-mesh face) is `None` for an animesh — an animated
        // object has no wearer bake, so its faces texture from ordinary fetches.
        let animesh = animesh_root(&mirrors.state, scoped);
        let (root, joints, bind_agent, slot) = if let Some((object, object_entity)) = animesh {
            // The animesh control avatar's root (a child of the linkset root, so
            // the skeleton tracks the object). Phase 4/§5: no per-object joint
            // entities — the submeshes bind every palette slot to the shared
            // dummy and are GPU-posed in place on the `Animesh` pose slot.
            let root = mirrors
                .control
                .ensure_spawned(object, object_entity, &mut stores.commands);
            let joints = vec![body.dummy_joint(); body.skeleton_joint_count()];
            (
                root,
                joints,
                None,
                sl_viewer_world_api::PoseSlotKey::Animesh(object),
            )
        } else {
            // The wearer avatar, found by chasing this mesh's parent links up to the
            // avatar root — a mesh body is worn as a multi-prim linkset whose parts
            // parent to the linkset root prim, not the avatar directly, so its direct
            // `parent` is not the avatar (P17.2 fix; verified live on a real mesh body).
            let Some(agent) = mirrors.avatars.wearer_of(scoped) else {
                if trace && skip_log.changed(scoped, "wearer avatar not resolved (parent chain)") {
                    // Classify the failure by walking the parent chain to where it
                    // stopped: a *tracked in-world* terminus means the object is
                    // genuinely not worn (an in-world rigged mesh that should never
                    // be in the attachment bind); an *untracked* terminus means the
                    // wearer / linkset-root object never arrived (a parenting gap).
                    match mirrors.avatars.avatar_root_walk(scoped) {
                        Ok(_resolved) => {}
                        Err((terminus, hops)) => {
                            let kind = match mirrors.state.objects().get(&terminus) {
                                Some(tracked) => format!(
                                    "tracked in-world object (is_root={}, attach_point={:?}, {})",
                                    tracked.is_root,
                                    tracked.attachment_point,
                                    pending_kind(builds.pending(tracked.entity)),
                                ),
                                None => {
                                    "UNTRACKED — its parent/root object never arrived".to_owned()
                                }
                            };
                            // Attribute the stuck attachment to the avatar that wears
                            // it: the update's `owner_id` is the wearer, so resolving
                            // it to a spawned avatar's name (when present) names which
                            // avatar is rendering wrong — e.g. a mesh head whose root
                            // is one of the UNTRACKED termini.
                            let (attach, owner) = mirrors.state.objects().get(&scoped).map_or_else(
                                || ("?".to_owned(), "?".to_owned()),
                                |worn| {
                                    let owner = mirrors.avatars.name_of(worn.owner_id).map_or_else(
                                        || worn.owner_id.to_string(),
                                        |name| format!("{name} [{}]", worn.owner_id),
                                    );
                                    (format!("{:?}", worn.attachment_point), owner)
                                },
                            );
                            info!(
                                "rigged attachment {scoped} (attach_point={attach}, \
                                 owner={owner}): wearer unresolved after {hops} hop(s); \
                                 chain terminus {terminus} is {kind}"
                            );
                        }
                    }
                }
                continue;
            };
            // The wearer's rigged body; retry next frame if the avatar (or its
            // body) is not spawned yet. Phase 4 removed the per-avatar joint
            // entities: a worn rig's `SkinnedMesh` binds every palette slot to
            // the single shared dummy joint (its wearer's canonical joint indices
            // ride the `GpuSkinBinding` below), so a full-skeleton-length vec of
            // dummies is all the skin mapping needs — `joints.get(index)` still
            // resolves any valid skeleton index to a (dummy) entity.
            let Some(root) = mirrors
                .avatars
                .body_root_of(agent)
                .filter(|_| mirrors.avatars.is_rigged(agent))
            else {
                if trace {
                    skip_log.note(scoped, "wearer body / skeleton not spawned yet");
                }
                continue;
            };
            let joints = vec![body.dummy_joint(); body.skeleton_joint_count()];
            (
                root,
                joints,
                Some(agent),
                sl_viewer_world_api::PoseSlotKey::Avatar(agent),
            )
        };
        let Some(fallback) = joints.first().copied() else {
            if trace {
                skip_log.note(scoped, "wearer skeleton has no joints");
            }
            continue;
        };
        // The decoded geometry + skin, cloned out so the immutable `mesh_manager`
        // borrow ends before the build borrows the other resources mutably.
        let (Some(decoded), Some(skin)) = (
            mesh_manager.decoded(key).map(Arc::clone),
            mesh_manager.skin(key).map(Arc::clone),
        ) else {
            if trace {
                skip_log.note(scoped, "attachment mesh / skin not decoded yet");
            }
            continue;
        };
        // Resolve the rig's own joint-name table against the avatar's skeleton
        // instance (unknown names fall back to the pelvis joint).
        // Map each rig joint name to the avatar's skeleton-instance joint entity;
        // an unresolved name (a bone or collision volume the skeleton lacks) falls
        // back to the pelvis, which would misplace those vertices, so it is logged.
        let mut unresolved: Vec<&str> = Vec::new();
        // The canonical skeleton joint index of each palette slot, built in
        // lockstep with the joint entities for the GPU-avatar real-skin
        // resolver (Phase 4 groundwork, `crate::gpu_avatars::GpuSkinBinding`).
        // An unresolved name binds to the pelvis `fallback` entity (joint 0),
        // so its canonical entry is 0 too — the canonical index always matches
        // the entity that palette slot actually skins to.
        let mut canonical: Vec<u32> = Vec::with_capacity(skin.joint_names.len());
        let joint_entities: Vec<Entity> = skin
            .joint_names
            .iter()
            .map(|name| {
                match body
                    .joint_index(name)
                    .and_then(|index| joints.get(index).copied().map(|entity| (index, entity)))
                {
                    Some((index, entity)) => {
                        canonical.push(u32::try_from(index).unwrap_or(0));
                        entity
                    }
                    None => {
                        unresolved.push(name.as_str());
                        canonical.push(0);
                        fallback
                    }
                }
            })
            .collect();
        if !unresolved.is_empty() {
            warn!(
                "rigged mesh {key}: {}/{} joint(s) unresolved, bound to pelvis: {:?}",
                unresolved.len(),
                skin.joint_names.len(),
                unresolved
            );
        }
        let texture_entry = build.texture_entry().to_vec();
        // The wearer's agent id (when known) keys its baked textures (P17.3): a
        // bake-on-mesh face is textured from the wearer's own bake, not a fetch. An
        // animesh has no wearer bake (`bind_agent` is `None`), so its faces texture
        // from ordinary fetches.
        let face_entities = build_rigged_submeshes(
            &RiggedBind {
                decoded: &decoded,
                skin: &skin,
                joint_entities: &joint_entities,
                canonical: &canonical,
                texture_entry: &texture_entry,
                root,
                slot,
                agent: bind_agent,
                // A worn mesh's submeshes carry their worn-object identity for the
                // attachment pies; an animesh (`bind_agent` `None`) is not worn.
                worn: bind_agent.is_some().then_some(scoped),
                object: scoped,
                mesh_key: key,
                holder: mirrors
                    .state
                    .objects()
                    .get(&scoped)
                    .map(|tracked| tracked.geometry),
            },
            &mut stores,
        );
        budget.remaining = budget.remaining.saturating_sub(1);
        if trace {
            // Bound (or built as empty — the `rendered no geometry` warn covers
            // that): stop tracing this attachment so a later re-attach starts fresh.
            skip_log.bound(scoped);
        }
        // The rigged build is done, but its inputs are kept with the skeleton it
        // bound to, so `route_in_world_rigged_meshes` can build it again should
        // its linkset change under it (a re-tessellation establishes a fresh one).
        let _finished = builds.finish_skinned_build(entity, slot);
        if let Some(mut tracked) = mirrors.state.tracked_mut(&scoped) {
            tracked.face_entities = face_entities;
            // The skinned mesh follows the skeleton joints directly, so the object
            // must not also be pinned to a rigid attachment-point node.
            tracked.parented = true;
        }
        // Fold the rig's joint position overrides into the skeleton it binds to (R1):
        // a fitted mesh body/head repositions the joints its inverse-bind matrices
        // were baked against, so without these the mesh distorts at the extremities.
        // For an animesh they go onto its own control avatar; for a worn mesh onto
        // the wearer (flagging it for a skeleton re-deform, the reference viewer's
        // `addAttachmentOverridesForObject`). Suppressible via
        // `SL_VIEWER_JOINT_OVERRIDES=0` (A/B against the pre-override behaviour).
        let overrides = if !mirrors.overrides.pose.joint_overrides_disabled {
            body.joint_overrides(&skin)
        } else {
            JointOverrides::default()
        };
        if !overrides.is_empty() {
            debug!(
                "rigged mesh {key}: {} joint position override(s), lock_scale={}",
                overrides.len(),
                overrides.lock_scale()
            );
        }
        // Whether this rig is *fitted* (P34.3): how many of the joints it binds are
        // collision volumes, and how many of those its own joint positions override
        // — an overridden volume is pinned by the rig and ignores the shape's volume
        // morphs (the reference does the same: `LLJoint::setPosition` yields to an
        // active attachment override). A rig that binds no volume at all cannot
        // follow the chest / belly / butt sliders however faithfully they resolve.
        let volumes_bound = skin
            .joint_names
            .iter()
            .filter(|name| body.is_collision_volume(name))
            .count();
        if volumes_bound > 0 {
            let volumes_pinned = skin
                .joint_names
                .iter()
                .filter(|name| {
                    body.is_collision_volume(name)
                        && body
                            .joint_index(name)
                            .is_some_and(|joint| overrides.position(joint).is_some())
                })
                .count();
            // Binding a volume means nothing if the rig puts no *weight* on it, so
            // report the share of the skin's total weight mass that rides the
            // collision volumes: that — not the joint list — is what decides whether
            // the shape's volume morphs move this mesh at all.
            let is_volume_slot: Vec<bool> = skin
                .joint_names
                .iter()
                .map(|name| body.is_collision_volume(name))
                .collect();
            let mut volume_mass = 0.0_f32;
            let mut total_mass = 0.0_f32;
            for submesh in &decoded.submeshes {
                let Some(weights) = submesh.weights.as_ref() else {
                    continue;
                };
                for vertex in weights {
                    for &(slot, weight) in &vertex.influences {
                        total_mass += weight;
                        if is_volume_slot.get(usize::from(slot)).copied() == Some(true) {
                            volume_mass += weight;
                        }
                    }
                }
            }
            let share = if total_mass > 0.0 {
                100.0 * volume_mass / total_mass
            } else {
                0.0
            };
            debug!(
                "rigged mesh {key}: binds {volumes_bound} collision volume(s), \
                 {volumes_pinned} pinned by its own joint overrides, \
                 {share:.1}% of its skin weight rides them"
            );
        } else {
            debug!("rigged mesh {key}: binds no collision volume (not a fitted rig)");
        }
        match (animesh, bind_agent) {
            (Some((object, _entity)), _) => {
                // The part holding the mesh is remembered with it, so the
                // overrides leave with the part when it is deleted or unlinked
                // (`prune_control_avatars`).
                if let Some(part) = mirrors
                    .state
                    .objects()
                    .get(&scoped)
                    .map(|tracked| tracked.full_key)
                {
                    mirrors
                        .control
                        .bind_part(object, part, key.uuid(), overrides);
                }
            }
            (None, Some(agent)) => {
                // The overrides, the worn mesh (for the avatar-state dump,
                // viewer-avatar-state-dump-replay) and the object holding it, so
                // they leave with the object on a detach.
                if let Some(object_key) = mirrors
                    .state
                    .objects()
                    .get(&scoped)
                    .map(|tracked| tracked.full_key)
                {
                    mirrors.avatars.bind_worn_rigged_mesh(
                        scoped,
                        object_key,
                        agent,
                        key.uuid(),
                        overrides,
                    );
                } else {
                    warn!("rigged mesh {key} bound for {agent} by untracked object {scoped}");
                    mirrors
                        .avatars
                        .record_joint_overrides(agent, key.uuid(), overrides);
                    mirrors.avatars.record_worn_rigged_mesh(agent, key.uuid());
                }
            }
            (None, None) => {}
        }
        debug!(
            "bound rigged mesh {key} to its skeleton: LOD {:?}, {} submesh(es), {} vertices, {} \
             indices",
            decoded.lod,
            decoded.submeshes.len(),
            decoded
                .submeshes
                .iter()
                .map(|submesh| submesh.positions.len())
                .sum::<usize>(),
            decoded
                .submeshes
                .iter()
                .map(|submesh| submesh.indices.len())
                .sum::<usize>(),
        );
    }
}

/// Spawn a control avatar (P29) for every tracked animesh root any part of whose
/// linkset has an animation playing, as soon as the animation arrives — rather
/// than waiting for its rigged mesh to bind (`apply_rigged_attachments`), which
/// can be many seconds later once the mesh's finest LOD decodes. The reference
/// viewer creates an `LLControlAvatar` when the object is detected as animated,
/// not when its geometry loads; spawning early means an `ObjectAnimation` that
/// arrives before the mesh decode is captured and posed the moment the mesh
/// binds, instead of being lost in the gap. The skeleton is invisible until a
/// mesh binds to it, so this only materialises for animesh we are actually
/// animating.
///
/// Each signalled **part** resolves to its flagged root through
/// [`animesh_root`] (P29.2): the sim keys `ObjectAnimation` by the prim holding
/// the animations, which is often a plain (un-flagged) linkset child — keying
/// the spawn on the root itself being signalled left every such animesh
/// permanently un-posed.
pub(crate) fn spawn_animesh_control_avatars(
    state: Res<ObjectState>,
    mut control: ResMut<ControlAvatarState>,
    body: Option<Res<AvatarBody>>,
    mut commands: Commands,
) {
    // Only spawn control avatars when the avatar asset library (the shared
    // skeleton the GPU rest solve needs) is present.
    if body.is_none() {
        return;
    }
    let parts = control.signalled_parts();
    let scoped_by_full = state.scoped_by_full_keys(&parts);
    let roots: HashSet<(ObjectKey, Entity)> = scoped_by_full
        .values()
        .filter_map(|&scoped| animesh_root(&state, scoped))
        .collect();
    for (key, entity) in roots {
        let _spawned = control.ensure_spawned(key, entity, &mut commands);
    }
}

/// Drop the control avatar of every animesh (P29) whose root object is no longer
/// tracked — removed, or its region left. The skeleton entities parent under the
/// object entity, so Bevy's recursive despawn already took them with the object;
/// this only clears the stale [`ControlAvatarState`] bookkeeping, so a re-rez
/// rebuilds a fresh control avatar. A surviving animesh's rigged part that was
/// deleted or unlinked releases its mesh's joint overrides here too.
///
/// The **signalled-animation sets are deliberately not pruned here** (P29.2):
/// an `ObjectAnimation` routinely arrives before its part's first
/// `ObjectUpdate` (and for a part we may never track at all), and pruning the
/// set by tracked-object liveness destroyed that early-arrival buffer the same
/// frame it was folded — the event cursor had advanced, so the animation was
/// gone for good. The reference keeps its signalled map for the session and
/// re-reads it whenever a control avatar is (re)built; only a safety cap
/// bounds ours (`ControlAvatarState::bound_signalled`).
pub(crate) fn prune_control_avatars(
    state: Res<ObjectState>,
    mut control: ResMut<ControlAvatarState>,
) {
    let live: HashSet<ObjectKey> = state
        .objects()
        .values()
        .map(|tracked| tracked.full_key)
        .collect();
    control.retain(|object| live.contains(&object));
    control.bound_signalled(|part| live.contains(&part));
    // A rigged part deleted from a surviving animesh, or unlinked from it,
    // takes its mesh's joint overrides along: the part must still be tracked
    // and still resolve to the root it bound to.
    let bound = control.bound_parts();
    if bound.is_empty() {
        return;
    }
    let parts: HashSet<ObjectKey> = bound.iter().map(|&(_root, part)| part).collect();
    let scoped_by_full = state.scoped_by_full_keys(&parts);
    let _dropped = control.release_departed_parts(|root, part| {
        scoped_by_full
            .get(&part)
            .and_then(|&scoped| animesh_root(&state, scoped))
            .is_some_and(|(resolved, _entity)| resolved == root)
    });
}

/// One skinned attachment's identity and rig: what it is, whose skeleton it
/// binds to, and which entities that skeleton's joints are.
struct RiggedBind<'a> {
    /// The decoded mesh asset.
    decoded: &'a DecodedMesh,
    /// Its skin block: joint names, weights, bindposes.
    skin: &'a MeshSkin,
    /// The joint entities of the skeleton it binds to, in canonical order.
    joint_entities: &'a [Entity],
    /// The canonical joint indices the skin's names resolve to.
    canonical: &'a [u32],
    /// The object's `TextureEntry`, which textures the submeshes.
    texture_entry: &'a [u8],
    /// The entity the submeshes are spawned under.
    root: Entity,
    /// The pose slot the GPU path publishes this rig under.
    slot: sl_viewer_world_api::PoseSlotKey,
    /// The wearer, or `None` for an animesh.
    agent: Option<AgentKey>,
    /// The worn object's id, carried onto the submeshes for the attachment pies.
    worn: Option<ScopedObjectId>,
    /// The object being bound, worn or animesh, whose id orders its alpha faces.
    object: ScopedObjectId,
    /// The mesh asset key, part of the geometry cache key.
    mesh_key: MeshKey,
    /// The object's geometry holder, which carries its PBR material table.
    holder: Option<Entity>,
}

/// Spawn one skinned child entity per non-empty submesh of a decoded rigged mesh
/// under the wearer avatar's body `root` (P17.2), each a Bevy `SkinnedMesh` bound
/// to the shared `joint_entities` (the avatar's skeleton-instance joints, in the
/// skin's `joint_names` order) and the mesh's own inverse bindposes, textured per
/// submesh via the Phase-6 pipeline exactly as the static mesh path is. Returns
/// the spawned entities so a detach (or the avatar leaving) can despawn them.
///
/// All submeshes share the mesh's single skin, so the inverse bindposes are built
/// once. The skinned vertices are computed in world space from the joint entities'
/// global transforms, so the entities are parented under the avatar body root only
/// for lifecycle and visibility — their own `Transform` does not place them.
///
/// The converted submesh [`Mesh`]es and the [`SkinnedMeshInverseBindposes`] are
/// shared across wearers through the [`GeometryCache`] rigged slots — both are
/// pure functions of the decoded asset, and sharing the *asset handles* is what
/// lets Bevy batch N wearers of the same body into one instanced draw per
/// submesh (batching keys on the mesh asset). The per-wearer state stays
/// per-entity: `SkinnedMesh::joints` is this wearer's own skeleton-instance
/// joint entities, and the per-face materials / bake textures are built per
/// spawn as before.
fn build_rigged_submeshes(bind: &RiggedBind<'_>, stores: &mut RiggedStores) -> Vec<Entity> {
    let &RiggedBind {
        decoded,
        skin,
        joint_entities,
        canonical,
        texture_entry,
        root,
        slot,
        agent,
        worn,
        object,
        mesh_key,
        holder: object_holder,
    } = bind;
    let entry = decode_texture_entry(texture_entry, decoded.submeshes.len());
    // The slot every face falls back to when the object carries no texture entry.
    let default_face = TextureFace::new(TextureKey::from(Uuid::nil()));
    // Shared across wearers of the same mesh asset at this decoded level: the
    // second wearer revives the first wearer's asset instead of minting its own.
    let rigged_key = (mesh_key, decoded.lod);
    let inverse_bindposes =
        stores
            .cache
            .revive_rigged_bindposes(rigged_key, &mut stores.bindposes)
            .unwrap_or_else(|| {
                let built = stores.bindposes.add(SkinnedMeshInverseBindposes::from(
                    rigged_inverse_bindposes(skin),
                ));
                stores.cache.record_rigged_bindposes(rigged_key, built.id());
                built
            });
    let log_faces = agent.is_some() && log_avatar_faces_enabled();
    // The GPU-avatar real-skin binding's canonical joint map (Phase 4
    // groundwork), shared by every submesh of this rig (they all skin to the
    // one `joint_names` list). Interned into an `Arc` once so each spawned
    // submesh clones a handle rather than the slice.
    let canonical_binding: Arc<[u32]> = Arc::from(canonical);
    // `@setcam_textures` draws an animesh standing in the world with its
    // texture, but not one worn (the reference skips every attachment).
    let forced = stores
        .overrides
        .as_deref()
        .and_then(|overrides| overrides.forced_texture)
        .filter(|_| worn.is_none())
        .map(ForcedFaceTexture);
    let mut face_entities = Vec::new();
    for (index, submesh) in decoded.submeshes.iter().enumerate() {
        // Skip a submesh with no renderable geometry — the explicit `NoGeometry`
        // marker *or* a `no_geometry == false` submesh that still decoded to zero
        // vertices. Converting the latter yields a zero-vertex mesh the GPU mesh
        // allocator floods the log over (viewer-r26) and which renders nothing.
        if !submesh.has_geometry() {
            continue;
        }
        // Revive the shared converted submesh, or convert once and record it
        // for the next wearer. The handle — not a per-wearer copy — is what
        // Bevy's draw batching keys on.
        let mesh = stores
            .cache
            .revive_rigged_submesh(rigged_key, index, &mut stores.meshes)
            .unwrap_or_else(|| {
                let converted = stores.meshes.add(to_bevy_rigged_mesh(submesh, skin));
                stores
                    .cache
                    .record_rigged_submesh(rigged_key, index, converted.id());
                converted
            });
        let own_face = entry.face(index).unwrap_or(&default_face);
        let drawn = drawn_face(own_face, forced.as_ref());
        let texture_face = &drawn;
        // A bake-on-mesh face (P17.3): its texture id is an `IMG_USE_BAKED_*`
        // sentinel meaning "show the wearer's own baked skin here". Tag it [`BomFace`]
        // (carrying the face's TE tint + UV) so `apply_bom_face_materials` textures it
        // from the wearer's own bake with the reference viewer's per-face tint / hide /
        // blend (R22) — never fetch the sentinel, which is not a real texture (the
        // P17.2 invisible-shell finding). Only when the wearer's agent is known;
        // otherwise fall through to a plain fetch.
        let bom = agent.and_then(|agent| {
            avatar_texture::use_baked_slot(texture_face.texture_id).map(|slot| {
                BomFace::new(
                    agent,
                    slot,
                    texture_face.color,
                    texture_face_uv_transform(texture_face),
                )
            })
        });
        if log_faces {
            log_rigged_face(mesh_key, index, texture_face, bom.as_ref());
        }
        let material = match &bom {
            // A BoM face owns its material so `apply_bom_face_materials` can give it
            // the reference per-face tint / blend / hide on the sampled bake; until
            // then it shows the neutral fallback (not the reddish skin placeholder).
            Some(bom) => stores
                .materials
                .add(bom_face_material(bom.tint(), bom.uv())),
            // A rigged mesh is always a worn attachment, so its face textures are
            // boosted (P20.2) — its skinned entity transform does not reflect its
            // on-screen size, so the pixel-area pass cannot rank it.
            None => face_material(
                texture_face,
                &mut FaceStores {
                    materials: &mut stores.materials,
                    manager: &mut stores.manager,
                    store: &stores.store,
                    prim_textures: &mut stores.prim_textures,
                },
                AVATAR_BOOST_PRIORITY,
                // A rigged face cannot alpha-mask (reference: `canRenderAsMask` is
                // false for rigged), so one with a genuinely transparent texture
                // alpha-*blends* — hair / eyelashes render soft, not as a solid card.
                // A texture with no real transparency stays opaque. (A rigged face
                // sampling a 5-channel bake is the separate BoM path in avatars.rs.)
                TextureAlpha::Blend,
            ),
        };
        // Every rigged face owns its material, so this reaches no other draw.
        if let Some(mut asset) = stores.materials.get_mut(&material) {
            asset.extension.write_depth = true;
        }
        // A rigged face honours its `LLMaterial` like any other: the alpha mode
        // decides whether its texture's alpha means anything at all, so a face set
        // to "none" over a zero-alpha texture is solid rather than invisible. A
        // bake-on-mesh face takes its alpha from the bake instead.
        let has_pbr = object_holder.is_some_and(|holder| {
            stores.render_materials.get(holder).is_ok_and(|table| {
                table
                    .faces
                    .iter()
                    .any(|(face, _id)| usize::from(*face) == index)
            })
        });
        if bom.is_none()
            && !has_pbr
            && let Some(material_id) = texture_face.material_id
            && !material_id.is_nil()
        {
            stores.legacy.register(material.clone(), material_id);
        }
        // The submesh index is the Linden face index; a mesh has few faces, so the
        // widening never saturates in practice (a clamp keeps it lint-clean).
        let face_index = u16::try_from(index).unwrap_or(u16::MAX);
        let face_id = PrimFaceId::new(face_index);
        let mut spawned = stores.commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            sl_viewer_world_api::RiggedDrawOrder {
                object: object.id.0,
                face: face_index,
            },
            SkinnedMesh {
                inverse_bindposes: inverse_bindposes.clone(),
                joints: joint_entities.to_vec(),
            },
            // Frustum culling is driven by the GPU-computed posed AABB
            // (`crate::gpu_avatars::stage::apply_gpu_avatar_bounds`) via this
            // submesh's `GpuSkinBinding` slot: its drawn vertices live wherever
            // the GPU palettes put them, not at this entity's transform, so the
            // real posed bound is read back and set on its `Aabb` rather than
            // opting culling out (Phase 5, retiring `NoFrustumCulling`).
            Transform::default(),
            Visibility::default(),
            PrimFaceEntity { face_id },
            ChildOf(root),
        ));
        if let Some(forced) = forced {
            spawned.insert(forced);
        }
        if let Some(bom) = bom {
            spawned.insert(bom);
        } else if let Some(holder) = object_holder {
            spawned.insert(sl_viewer_world_objects::materials::RiggedFaceHolder {
                holder,
                glow: texture_face.glow,
            });
        }
        // A worn rigged submesh is part of its wearer's drawn silhouette — on a
        // modern mesh-body avatar the *base* body is hidden, so without this tag
        // the wearer would have no pickable geometry in the GPU pick view
        // (`sl_viewer_world_view::gpu_pick`). An animesh (no wearer, `agent` `None`) is not an
        // avatar and stays untagged, matching the reference viewer's
        // control-avatar exclusion from avatar picking.
        if let Some(agent) = agent {
            spawned.insert(AvatarPickTarget::new(agent));
        }
        // The GPU-avatar real-skin binding (§1.1): the pose slot + per-slot
        // canonical joint indices, so pass D resolves this submesh's palette in
        // place. Both a worn avatar rig (`PoseSlotKey::Avatar`) and an animesh
        // control-avatar submesh (`PoseSlotKey::Animesh`) bind it — only the
        // avatar pick target above distinguishes them.
        spawned.insert(crate::gpu_avatars::GpuSkinBinding {
            slot,
            canonical: Arc::clone(&canonical_binding),
        });
        // …and the worn-object identity beside it, so that same pick can route a
        // hit on this submesh to the attachment pies (`sl_client_bevy_viewer::attachment_menu`)
        // instead of the wearer's plain avatar pie.
        if let Some(scoped) = worn {
            spawned.insert(WornPickTarget { scoped });
        }
        face_entities.push(spawned.id());
    }
    // Every submesh was dropped as empty above, so this worn rigged attachment
    // renders NOTHING — the "boots / hair missing while the rest of the avatar
    // draws" symptom (roadmap viewer-mesh-hair-not-rendering). Surface it, with the
    // decoded LOD and per-submesh vertex counts, so an intermittent and otherwise
    // silent drop is observable: it distinguishes a genuinely-empty chosen LOD
    // block (the author put no geometry there — the fix is a coarser-LOD fallback)
    // from an `sl-mesh` decode gap yielding zero vertices for a block that has data
    // (a decoder bug to fix, not mask). Rigged meshes are forced to the finest
    // block (`upgrade_to_finest`), so this is the finest available LOD.
    if face_entities.is_empty() && !decoded.submeshes.is_empty() {
        let vertex_counts: Vec<usize> = decoded
            .submeshes
            .iter()
            .map(|submesh| submesh.positions.len())
            .collect();
        warn!(
            "rigged attachment {mesh_key} rendered no geometry: all {} submesh(es) \
             empty at LOD {:?} (vertex counts {vertex_counts:?}); agent={agent:?} worn={worn:?}",
            decoded.submeshes.len(),
            decoded.lod,
        );
    }
    face_entities
}

/// Log one rigged-mesh face's `TextureEntry` for BoM diagnostics (R22, gated by
/// `SL_VIEWER_LOG_AVATAR_FACES=1`): its sampled bake slot (an `IMG_USE_BAKED_*`
/// sentinel) or real texture id, plus the tint and UV placement the reference
/// viewer applies. The tint alpha reveals a hidden alpha-cut / "onion shell" layer
/// (`tint a=0`) and the slot reveals whether a mesh body's arm samples the classic
/// `upper` bake or a `universal` (`leftarm`/`aux*`) one.
fn log_rigged_face(mesh_key: MeshKey, index: usize, face: &TextureFace, bom: Option<&BomFace>) {
    let [r, g, b, a] = face.color;
    let source = match bom {
        Some(bom) => format!("BoM slot {}", bom.slot_name()),
        None => format!("tex {}", face.texture_id),
    };
    info!(
        "rigged face {mesh_key} #{index}: {source} tint=({r},{g},{b},a={a}) \
         repeats=({:.3},{:.3}) offset=({:.3},{:.3}) rot={:.3}",
        face.scale_s, face.scale_t, face.offset_s, face.offset_t, face.rotation
    );
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{ChildOf, Entity, Vec3, World};
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        AgentKey, CircuitId, ObjectKey, PrimLod, RegionLocalObjectId, ScopedObjectId, SlIdentity,
        Uuid, pcode,
    };

    use crate::animesh::ControlAvatarState;
    use crate::avatars::AvatarBody;
    use sl_viewer_world_api::{
        AvatarState, HudState, INITIAL_TREE_TIER, ObjectState, ShapeFingerprint, TrackedObject,
    };
    use sl_viewer_world_objects::objects::fixture_object;

    use super::{
        AttachmentAdoptSkipLog, RigPlacement, adopt_pending_attachments, own_wearer_first,
        prune_control_avatars, rig_placement,
    };

    /// A boxed test error, so a test can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The own outfit is built first wherever the scene listed it, and the
    /// order inside the own items and the others is kept.
    #[test]
    fn the_own_outfit_goes_ahead_of_a_crowd() {
        let ordered = own_wearer_first(vec![1, 10, 2, 11, 3], |&item| item >= 10);
        assert_eq!(
            ordered,
            vec![(10, true), (11, true), (1, false), (2, false), (3, false)]
        );
    }

    /// The wearer's avatar object, as the object mirror scopes it.
    const WEARER: ScopedObjectId = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(100));

    /// The worn object's own scoped id.
    const WORN: ScopedObjectId = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(101));

    /// The wearer's agent id.
    fn wearer_agent() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xa1_7a_12))
    }

    /// A tracked worn object on `point_id`, hanging off [`WEARER`] and not yet
    /// parented — exactly what the object ingest leaves for the seating pass.
    fn worn_object(entity: Entity, geometry: Entity, point_id: u8) -> TrackedObject {
        let object = fixture_object(pcode::PRIMITIVE);
        TrackedObject {
            entity,
            full_key: ObjectKey::from(Uuid::from_u128(0x_0b_1e_c7)),
            geometry,
            shape: ShapeFingerprint::of(&object),
            parent: WEARER,
            is_root: false,
            parented: false,
            attachment_point: Some(point_id),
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

    /// A world holding one worn object on `point_id` and a rigged wearer, with
    /// `nodes` as the wearer body's attachment-point node table. Returns the
    /// world and the worn object's entity.
    fn world_with_worn_object(point_id: u8, nodes: &[u8]) -> (World, Entity) {
        let mut world = World::new();
        let dummy_joint = world.spawn_empty().id();
        let entity = world.spawn_empty().id();
        let geometry = world.spawn_empty().id();
        let mut objects = ObjectState::default();
        let _replaced = objects.insert_tracked(WORN, worn_object(entity, geometry, point_id));
        let mut avatars = AvatarState::default();
        let agent = wearer_agent();
        let _prior = avatars.by_scoped.insert(WEARER, agent);
        let table = nodes
            .iter()
            .map(|&point| (point, world.spawn_empty().id()))
            .collect();
        let _prior_nodes = avatars.attachment_nodes.insert(agent, table);
        world.insert_resource(objects);
        world.insert_resource(avatars);
        world.insert_resource(AvatarBody::empty_for_test(dummy_joint));
        world.insert_resource(HudState::default());
        world.insert_resource(SlIdentity::default());
        world.insert_resource(AttachmentAdoptSkipLog::default());
        (world, entity)
    }

    /// The seating pass parents a worn prim to its wearer's node for that point,
    /// and marks it seated so it is not retried.
    ///
    /// This is the whole of what makes a worn prim visible: an object left at the
    /// world root instead is drawn at the region origin with its wearer-relative
    /// offset, which reads as "the attachment never appeared".
    #[test]
    fn a_worn_prim_is_parented_to_its_wearers_point_node() -> Result<(), TestError> {
        let (mut world, entity) = world_with_worn_object(6, &[5, 6, 7]);
        let node = world
            .resource::<AvatarState>()
            .attachment_point_entity(WEARER, 6)
            .ok_or("the fixture must carry a node for point 6")?;
        world
            .run_system_once(adopt_pending_attachments)
            .map_err(|error| format!("the seating pass must run: {error}"))?;
        assert_eq!(
            world.get::<ChildOf>(entity).map(ChildOf::parent),
            Some(node),
            "the worn prim must hang off its wearer's point-6 node"
        );
        assert!(
            world
                .resource::<ObjectState>()
                .objects()
                .get(&WORN)
                .is_some_and(|tracked| tracked.parented),
            "a seated attachment must be marked parented so it is not retried"
        );
        Ok(())
    }

    /// A point the wearer's body carries no node for leaves the object parentless
    /// and *unmarked*, so it is retried once the body that does carry the point is
    /// spawned — rather than being dropped for the session.
    #[test]
    fn a_point_with_no_node_is_left_pending() -> Result<(), TestError> {
        let (mut world, entity) = world_with_worn_object(6, &[5, 7]);
        world
            .run_system_once(adopt_pending_attachments)
            .map_err(|error| format!("the seating pass must run: {error}"))?;
        assert_eq!(
            world.get::<ChildOf>(entity).map(ChildOf::parent),
            None,
            "with no node for its point the object must stay at the world root"
        );
        assert!(
            world
                .resource::<ObjectState>()
                .objects()
                .get(&WORN)
                .is_some_and(|tracked| !tracked.parented),
            "an unseated attachment must stay pending for a later frame"
        );
        Ok(())
    }

    /// Where each shape of linkset puts a rigged mesh: skinned only when it is
    /// worn or animated, static when its chain ends at an ordinary in-world
    /// root, and undecided while a link in the chain has not arrived.
    ///
    /// The undecided case is the one that matters most. A worn attachment whose
    /// root update was lost looks exactly like a linkset child with no root; if
    /// that were taken for "in the world", a shoe would render as a static mesh
    /// at the region origin the moment its root went missing.
    #[test]
    fn a_rigged_mesh_is_skinned_only_when_worn_or_animated() {
        let circuit = CircuitId::new(1);
        let scoped = |id: u32| ScopedObjectId::new(circuit, RegionLocalObjectId(id));
        let mut world = World::new();
        let mut entity = || world.spawn_empty().id();
        let mut state = ObjectState::default();
        let mut avatar_entities = Vec::new();
        let mut unclassified = Vec::new();
        let mut track =
            |id: u32, parent: u32, attachment_point: Option<u8>, animated: bool, entity: Entity| {
                let _replaced = state.insert_tracked(
                    scoped(id),
                    TrackedObject {
                        parent: scoped(parent),
                        is_root: parent == id,
                        attachment_point,
                        animated,
                        ..worn_object(entity, entity, 0)
                    },
                );
            };
        // An in-world linkset: root 1, rigged child 2.
        track(1, 1, None, false, entity());
        track(2, 1, None, false, entity());
        // A child whose root (3) never arrived.
        track(4, 3, None, false, entity());
        // A worn linkset on avatar 10: root 11 on point 5, rigged child 12.
        let avatar = entity();
        avatar_entities.push(avatar);
        track(10, 10, None, false, avatar);
        track(11, 10, Some(5), false, entity());
        track(12, 11, None, false, entity());
        // An attachment root whose point has not been read, on that avatar.
        track(13, 10, None, false, entity());
        // An animated in-world linkset: root 20, rigged child 21.
        track(20, 20, None, true, entity());
        track(21, 20, None, false, entity());
        // An in-world root whose entity cannot be classified yet.
        let fresh = entity();
        unclassified.push(fresh);
        track(30, 30, None, false, fresh);
        track(31, 30, None, false, entity());

        let is_avatar = |entity: Entity| {
            (!unclassified.contains(&entity)).then(|| avatar_entities.contains(&entity))
        };
        let placement = |id: u32| rig_placement(&state, scoped(id), is_avatar);
        assert_eq!(placement(1), RigPlacement::InWorld, "an in-world root");
        assert_eq!(placement(2), RigPlacement::InWorld, "a child of one");
        assert_eq!(
            placement(4),
            RigPlacement::Unresolved,
            "a child with no root"
        );
        assert_eq!(placement(11), RigPlacement::Bound, "a worn root");
        assert_eq!(placement(12), RigPlacement::Bound, "a child of a worn root");
        assert_eq!(
            placement(13),
            RigPlacement::Bound,
            "a root on an avatar, point unread"
        );
        assert_eq!(placement(20), RigPlacement::Bound, "an animated root");
        assert_eq!(
            placement(21),
            RigPlacement::Bound,
            "a child of an animated root"
        );
        assert_eq!(
            placement(31),
            RigPlacement::Unresolved,
            "a root not yet classified decides nothing"
        );
        assert_eq!(
            placement(99),
            RigPlacement::Unresolved,
            "an untracked object"
        );
    }

    /// A rig moving joint `joint` up by `metres`.
    fn rig(joint: usize, metres: f32) -> sl_client_bevy::JointOverrides {
        let mut overrides = sl_client_bevy::JointOverrides::default();
        overrides.set_position(joint, Vec3::new(0.0, 0.0, metres));
        overrides
    }

    /// The grid-wide key of the linkset object with local id `id`.
    fn linkset_key(id: u32) -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(0x0a_0000 | u128::from(id)))
    }

    /// Which of the joints the tests' rigs move (0 to 9) the control avatar of
    /// `root` moves, in order.
    fn animesh_moved_joints(world: &World, root: ObjectKey) -> Vec<usize> {
        let effective = world
            .resource::<ControlAvatarState>()
            .effective_overrides(root);
        (0..10)
            .filter(|joint| effective.position(*joint).is_some())
            .collect()
    }

    /// A rigged part unlinked from an animated object, or deleted from it,
    /// takes its rig's joint overrides off the control avatar's skeleton
    /// (`LLControlAvatar::updateAttachmentOverrides` from
    /// `unlinkControlAvatar` and `markDead`), and the parts still linked keep
    /// theirs.
    #[test]
    fn a_rigged_part_leaving_an_animesh_takes_its_joint_overrides_along() -> Result<(), TestError> {
        let circuit = CircuitId::new(1);
        let scoped = move |id: u32| ScopedObjectId::new(circuit, RegionLocalObjectId(id));
        let mut world = World::new();
        let mut state = ObjectState::default();
        // The animated root 1 with rigged children 2, 3 and 4.
        for (id, parent) in [(1, 1), (2, 1), (3, 1), (4, 1)] {
            let entity = world.spawn_empty().id();
            let _replaced = state.insert_tracked(
                scoped(id),
                TrackedObject {
                    full_key: linkset_key(id),
                    parent: scoped(parent),
                    is_root: parent == id,
                    attachment_point: None,
                    animated: id == 1,
                    ..worn_object(entity, entity, 0)
                },
            );
        }
        let root = linkset_key(1);
        let mut control = ControlAvatarState::default();
        control.insert_for_test(root, Entity::PLACEHOLDER);
        control.bind_part(root, linkset_key(2), Uuid::from_u128(0xb2), rig(2, 0.1));
        control.bind_part(root, linkset_key(3), Uuid::from_u128(0xb3), rig(3, 0.1));
        control.bind_part(root, linkset_key(4), Uuid::from_u128(0xb4), rig(4, 0.1));
        world.insert_resource(state);
        world.insert_resource(control);

        world
            .run_system_once(prune_control_avatars)
            .map_err(|error| format!("the prune must run: {error}"))?;
        assert_eq!(
            animesh_moved_joints(&world, root),
            vec![2, 3, 4],
            "every part is still linked"
        );

        // Part 3 is unlinked: it becomes a root of its own.
        {
            let mut objects = world.resource_mut::<ObjectState>();
            let mut tracked = objects.tracked_mut(&scoped(3)).ok_or("part 3 is tracked")?;
            tracked.parent = scoped(3);
            tracked.is_root = true;
        }
        let generation = world
            .resource::<ControlAvatarState>()
            .overrides_generation(root);
        world
            .run_system_once(prune_control_avatars)
            .map_err(|error| format!("the prune must run: {error}"))?;
        assert_eq!(animesh_moved_joints(&world, root), vec![2, 4]);
        assert_ne!(
            world
                .resource::<ControlAvatarState>()
                .overrides_generation(root),
            generation,
            "the skeleton's rest rows are recomposed"
        );

        // Part 4 is deleted.
        world
            .run_system_once(
                move |mut objects: bevy::prelude::ResMut<ObjectState>,
                      mut commands: bevy::prelude::Commands| {
                    let _dropped = objects.remove_object(scoped(4), &mut commands);
                },
            )
            .map_err(|error| format!("the removal must run: {error}"))?;
        world
            .run_system_once(prune_control_avatars)
            .map_err(|error| format!("the prune must run: {error}"))?;
        assert_eq!(animesh_moved_joints(&world, root), vec![2]);
        assert!(
            world
                .resource::<ControlAvatarState>()
                .has_control_avatar(root),
            "the animesh itself stays"
        );
        Ok(())
    }

    /// A rigged part built skinned to an animated object is built again when
    /// its linkset changes under it, as the reference rebuilds the drawable:
    /// static once unlinked into the world or once its object is no longer
    /// animated, bound again once linked into another animated object, and
    /// left alone while it still belongs, while its chain cannot be read, and
    /// when it is worn.
    #[test]
    fn a_skinned_part_is_built_again_when_its_linkset_changes() -> Result<(), TestError> {
        use super::{SkinnedReroute, skinned_reroute};
        use sl_viewer_world_api::PoseSlotKey;

        let circuit = CircuitId::new(1);
        let scoped = move |id: u32| ScopedObjectId::new(circuit, RegionLocalObjectId(id));
        let mut world = World::new();
        let mut state = ObjectState::default();
        // Animated object 1 with rigged parts 2, 3 and 4; animated object 5;
        // the still object 7; and part 9, whose root 8 has not arrived.
        for (id, parent, animated) in [
            (1, 1, true),
            (2, 1, false),
            (3, 1, false),
            (4, 1, false),
            (5, 5, true),
            (7, 7, false),
            (9, 8, false),
        ] {
            let entity = world.spawn_empty().id();
            let _replaced = state.insert_tracked(
                scoped(id),
                TrackedObject {
                    full_key: linkset_key(id),
                    parent: scoped(parent),
                    is_root: parent == id,
                    attachment_point: None,
                    animated,
                    ..worn_object(entity, entity, 0)
                },
            );
        }
        let avatars = AvatarState::default();
        let is_avatar = |_entity: Entity| Some(false);
        let first = PoseSlotKey::Animesh(linkset_key(1));
        let reroute = |state: &ObjectState, id: u32, slot: PoseSlotKey| {
            skinned_reroute(state, &avatars, scoped(id), slot, is_avatar)
        };

        assert_eq!(reroute(&state, 2, first), None, "still linked");
        assert_eq!(reroute(&state, 9, first), None, "its root has not arrived");
        assert_eq!(
            reroute(&state, 7, PoseSlotKey::Avatar(wearer_agent())),
            None,
            "a worn mesh is not re-checked"
        );

        // Part 2 is unlinked into the world, part 3 linked into object 5.
        {
            let mut tracked = state.tracked_mut(&scoped(2)).ok_or("part 2 is tracked")?;
            tracked.parent = scoped(2);
            tracked.is_root = true;
        }
        {
            let mut tracked = state.tracked_mut(&scoped(3)).ok_or("part 3 is tracked")?;
            tracked.parent = scoped(5);
        }
        assert_eq!(reroute(&state, 2, first), Some(SkinnedReroute::Static));
        assert_eq!(reroute(&state, 3, first), Some(SkinnedReroute::Rebind));
        assert_eq!(
            reroute(&state, 3, PoseSlotKey::Animesh(linkset_key(5))),
            None,
            "bound again to object 5, it stays"
        );
        assert_eq!(reroute(&state, 4, first), None, "part 4 stays linked");

        // Object 1 is no longer animated: its part is drawn static.
        {
            let mut tracked = state.tracked_mut(&scoped(1)).ok_or("root 1 is tracked")?;
            tracked.animated = false;
        }
        assert_eq!(reroute(&state, 4, first), Some(SkinnedReroute::Static));
        Ok(())
    }
}
