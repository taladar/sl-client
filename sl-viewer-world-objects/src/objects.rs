//! Object lifecycle: fold the session's object stream into a Bevy scene graph,
//! one entity per in-world object, kept current across adds, updates, and
//! removes.
//!
//! This is the Phase 5.1 slice — the lifecycle skeleton the later rendering
//! phases hang geometry on:
//!
//! - each [`SlSessionEvent::ObjectAdded`] spawns an entity, tagged with a
//!   [`SceneObject`] marker classifying it (avatar / mesh / sculpt / plain prim /
//!   other), and its `Transform` set from the object's kinematic
//!   [`motion`](sl_client_bevy::ObjectMotion) and scale via the Second Life →
//!   Bevy [coordinate map](sl_viewer_kit::coords);
//! - each [`SlSessionEvent::ObjectUpdated`] moves the existing entity (a
//!   motion-only update just re-places it) and, only when the object's *shape*
//!   parameters actually change, re-tessellates its geometry (a motion update
//!   never re-tessellates);
//! - linkset children are parented to their root entity so the root's transform
//!   carries the whole set; a child that arrives before its root is held
//!   parentless and re-parented once the root appears;
//! - each [`SlSessionEvent::ObjectRemoved`] despawns the entity (and, via Bevy's
//!   hierarchy, its parented children — including the face meshes) and drops it —
//!   and any tracked descendants — from the map.
//!
//! Since Phase 5.2 a plain prim ([`ObjectCategory::Prim`]) is tessellated with
//! [`sl_prim`](sl_client_bevy) — since P21.3 at the [`PrimLod`] its on-screen
//! size warrants, not a fixed level — and rendered as
//! one child entity per [`PrimFace`](sl_client_bevy::PrimFace) parented to the
//! object entity — so each face can carry its own material — kept in Second Life
//! space with the object entity's `Transform` carrying the single basis change
//! (and the object's scale / rotation / position). Since Phase 6 each face
//! carries its own diffuse material built from the object's decoded
//! [`TextureEntry`](sl_client_bevy::TextureEntry) slot (tint + texture) by the
//! [`textures`](crate::textures) pipeline. Since Phase 7 a mesh object fetches
//! and decodes its `LLMesh` asset through the shared [`MeshManager`] and spawns
//! one child entity per submesh; since Phase 9 a sculpted prim fetches its sculpt
//! map through the shared [`TextureManager`], stitches it into geometry with
//! [`tessellate_sculpt`] (likewise at its own [`PrimLod`]), and spawns its face
//! the same way. Avatar placeholders
//! (P10) attach their geometry to these entities in the same way.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, DecodedMesh, DecodedTexture, FlexiAttributes, FlexiChain, GRASS_MAX_BLADES, MeshKey,
    Object, PrimFaceId, PrimLod, PrimMesh, PrimShapeFloat, PrimShapeParams, Priority,
    ReflectionProbeFlags, RegionHandle, Rotation, ScopedObjectId, SculptOrMeshKey, SlEvent,
    SlIdentity, SlSessionEvent, SurfaceInfo, TREE_RADIUS_SCALE_FACTOR, TREE_YAW_DEGREES,
    TextureFace, TextureKey, Uuid, Vector, decode_texture_entry, grass_geometry, grass_species,
    pcode, planar_texgen_uv, tessellate, tessellate_sculpt, tessellate_with_path,
    to_bevy_grass_mesh, to_bevy_mesh, to_bevy_prim_mesh, to_bevy_tree_mesh,
    tree_billboard_geometry, tree_geometry, tree_species,
};

use crate::asset_budget::MeshUploadBudget;
use bevy::app::Propagate;
use sl_viewer_kit::coords::{
    origin_shift_bevy, region_offset_bevy, sl_rotation_to_quat, sl_to_bevy_object_rotation,
    sl_to_bevy_vec,
};
use sl_viewer_kit::face_material::FaceMaterial;
use sl_viewer_kit::flexi::{
    FLEXI_LOD, FlexiSimState, apply_flexi, flexi_attributes, flexi_from_object,
};
use sl_viewer_kit::geometry_cache::{GeometryCache, GeometryKey, ScaleMm, scale_mm};
use sl_viewer_world_api::DecodedTextures;
use sl_viewer_world_api::rlv::RlvRenderOverrides;
use sl_viewer_world_api::targeted_ray_cast::{TargetVisibility, TargetedRayCast};
use sl_viewer_world_api::world_has_keyboard;
use sl_viewer_world_api::world_scoped::{WorldPurge, WorldScoped};
use sl_viewer_world_api::{
    AVATAR_BOOST_PRIORITY, FLAGS_USE_PHYSICS, INITIAL_TREE_TIER, MAX_PARENT_WALK, ObjectLight,
    ObjectParticleSystem, ObjectPickSummary, ObjectReflectionProbe, ObjectSpin, ObjectState,
    PhysicalObject, PoseSlotKey, ShapeFingerprint, SurfaceFrame, TrackedObject, TreeTier,
    ViewerCamera, is_hud_point, light_from_object, particles_from_object,
    reflection_probe_from_object, surface_info_from_hit,
};

use crate::legacy_materials::LegacyMaterialManager;
use crate::material_cache::{MaterialCache, MaterialInternContext, SharedFaceMaterial};
use crate::materials::ObjectRenderMaterials;
use crate::meshes::{MeshDecoded, MeshManager};
use crate::render_priority::HUD_BOOST_PRIORITY;
use crate::texture_anim::{ObjectTextureAnimation, running_texture_animation};
use sl_viewer_kit::probe_layers::{dynamic_render_layers, world_geom_render_layers};
// These moved down to the world API so the crates that only name them no
// longer depend on the object layer's systems; re-exported here so the
// call sites that address them through this module are unchanged.
use crate::textures::{
    FaceStores, PrimTextures, TextureAlpha, TextureDecoded, TextureManager, face_material,
    intern_face_material,
};
pub use sl_viewer_world_api::{ObjectCategory, ObjectDebugInfo, SceneObject, fixture_object};

/// The tracing target of the per-face texture-edit diagnostics: the entry a
/// commit builds from the rendered faces (`sl-viewer-edit`'s Texture tab) and
/// the per-face `TextureFace` each rebuilt face is composed from (this crate's
/// face spawn).
///
/// Off by default; turn it on with `RUST_LOG=info,sl_viewer::texture_edit=debug`
/// to see, for one edit, which Linden faces the viewer found, what it put on the
/// wire, and what it drew back — the three places a "the edit skipped one face"
/// report can come apart.
pub const TEXTURE_EDIT_LOG_TARGET: &str = "sl_viewer::texture_edit";

/// A marker component tagging one child entity as a single tessellated
/// [`PrimFace`](sl_client_bevy::PrimFace) of its parent prim, carrying the
/// Linden face index its material is looked up by (`TextureEntry.faces[face_id]`).
///
/// Phase 6 builds each face's diffuse material at tessellation time (indexing the
/// `TextureEntry` by this face index); the marker's `face_id` is retained for the
/// later phases that re-address an individual face (per-face material overrides,
/// object picking).
#[derive(Component, Debug, Clone, Copy)]
pub struct PrimFaceEntity {
    /// The Linden semantic face index this face is textured from.
    pub face_id: PrimFaceId,
}

/// The decoded [`TextureFace`] a face entity was built from, carried so the
/// `pick_object` crosshair tool can report the exact per-face texture
/// placement (repeats / offset / rotation / texgen / texture id) of whatever is
/// under the crosshair — the ground truth for debugging a texture-mapping bug.
#[derive(Component, Debug, Clone, Copy)]
pub struct FaceTextureDebug(pub TextureFace);

/// The texture `@setcam_textures` put on a face in place of its own; declared
/// beside [`RlvRenderOverrides`] so the automation's world model can read it.
/// [`FaceTextureDebug`] keeps the face's own texture entry, and every path that
/// composes a face's material again from it composes [`drawn_face`] instead.
pub use sl_viewer_world_api::rlv::ForcedFaceTexture;

/// The face `face` is drawn as: itself, or with the texture `forced` names in
/// place of its own.
#[must_use]
pub const fn drawn_face(face: &TextureFace, forced: Option<&ForcedFaceTexture>) -> TextureFace {
    let mut drawn = *face;
    if let Some(ForcedFaceTexture(texture)) = forced {
        drawn.texture_id = *texture;
    }
    drawn
}

/// A face hidden because a **transparency gate** excluded it from every draw
/// batch, rather than because something above it in the hierarchy is hidden.
///
/// Two gates write it, one per material kind, both ports of
/// `LLVOVolume::rebuildGeom`:
///
/// - the legacy one, `is_fully_transparent` on the face's `TextureEntry` tint,
///   decided at face build (`spawn_face_entity`);
/// - the glTF one, on a PBR face's composed base-colour alpha, decided whenever
///   its render material is composed
///   ([`materials::pbr_face_is_fully_transparent`](crate::materials::pbr_face_is_fully_transparent)).
///
/// The mark exists because "hidden" alone is ambiguous and two callers need to
/// tell the two apart. A **click-select** in build mode must still reach an
/// invisible prim (the reference's `SelectInvisibleObjects`) while staying off a
/// derendered avatar, so [`ObjectPicker::pick`] admits a hidden entity only when
/// it carries this. The `P` probe reports it, so a face that is deliberately not
/// drawn does not read as a renderer bug.
#[derive(Component, Debug, Clone, Copy)]
pub struct TransparencyCulled;

/// The object's last-received Second Life transform, mirrored onto its entity
/// for the object-editing surfaces (the selection set, the build floater's
/// numeric fields, and the transform gizmos — `viewer-object-selection-core` /
/// `viewer-transform-gizmos`).
///
/// These are the wire-space values an edit round-trips: a **root**'s position /
/// rotation are region-local, a linkset **child**'s are parent-relative —
/// exactly the frame `MultipleObjectUpdate` expects them back in. Refreshed on
/// every object update (including a local echo applied by the edit tools), so
/// readers never re-derive Second Life values from the Bevy transform.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ObjectSlMotion {
    /// The position, in region-local metres (root) or parent-relative metres
    /// (linkset child).
    pub position: Vector,
    /// The orientation, in the same frame as [`position`](Self::position).
    pub rotation: Rotation,
    /// The object's size in metres per axis.
    pub scale: Vector,
    /// Whether this object is a linkset root (no parent object).
    pub is_root: bool,
    /// Whether this object is worn on an avatar (attachments are edited through
    /// the attachment path, not the world gizmos).
    pub attachment: bool,
}

/// Marks a **linkset-root** object entity — one placed in absolute scene space
/// (offset from the scene origin by its region's global metres,
/// `object_transform`), as opposed to a linkset child (parent-relative) or an
/// attachment (skeleton-joint-relative).
///
/// When the scene origin moves — a region crossing, or a teleport to an
/// already-connected region — [`recenter_objects`] shifts every entity carrying
/// this marker by the same uniform delta the camera and terrain shift by, so a
/// static object (one receiving no fresh update across the handover) stays put in
/// the world rather than piling into the new region. A child / attachment carries
/// no marker: its parent already carries it across.
#[derive(Component, Debug, Clone, Copy)]
pub struct WorldRootObject;

/// Tags a worn **rigged** submesh with the tracked worn object its geometry
/// belongs to.
///
/// A rigged submesh hangs off the wearer's body root (not its own object
/// entity, see the avatar layer's `rigged_attachments::apply_rigged_attachments`),
/// so a hit on it cannot be walked up the entity hierarchy to a
/// [`SceneObject`]; this component carries the
/// identity instead. The GPU pick-tag assignment
/// (`sl_viewer_world_view::gpu_pick::assign_avatar_pick_tags`) reads it so a right-click
/// on a worn mesh resolves to the **attachment** pies
/// (`sl_client_bevy_viewer::attachment_menu`, submesh → worn object → wearer) rather than
/// the wearer's plain avatar pie — the wearer itself rides the sibling
/// [`AvatarPickTarget`](sl_viewer_world_api::AvatarPickTarget). An animesh
/// submesh (no wearer) is never tagged.
#[derive(Component, Debug, Clone, Copy)]
pub struct WornPickTarget {
    /// The scoped id of the worn object this submesh renders.
    pub scoped: ScopedObjectId,
}

/// The `ExtendedMesh` `ANIMATED_MESH_ENABLED` flag (`llprimitive.h`): the object
/// is an animated object (animesh).
const ANIMATED_MESH_ENABLED_FLAG: u32 = 0x1;

/// Whether `object` carries the animated-object (animesh) flag in its
/// `ExtendedMesh` extra params.
fn is_animated_object(object: &Object) -> bool {
    object
        .extra
        .extended_mesh
        .as_ref()
        .is_some_and(|mesh| mesh.flags & ANIMATED_MESH_ENABLED_FLAG != 0)
}

/// The request-time (base) fetch priority for an object's textures and mesh
/// geometry (P20.2): a worn avatar attachment is boosted so it loads with the
/// avatar rather than queued behind the surrounding scene — its skinned / joint-
/// parented entity transform does not reflect its on-screen size, so the
/// pixel-area render-priority pass cannot rank it, and the base priority (which
/// the driver never demotes below) is what keeps it ahead. Ordinary scene objects
/// start [idle](Priority::IDLE) and are ranked purely by on-screen pixel area.
///
/// A HUD attachment (P35.1) is boosted a step higher still, mirroring the
/// reference viewer's `BOOST_HUD`: it hangs off the screen, always in front of the
/// eye and at full size, so it is never worth deferring behind world content.
///
/// Keyed on the object carrying an attachment point (a worn attachment root); a
/// linkset child of a multi-prim attachment is not itself flagged, so this is the
/// common single-object attachment case. (A HUD linkset's children are boosted by
/// the render-priority pass instead, which sees the whole routed subtree.)
const fn worn_base_priority(object: &Object) -> Priority {
    match object.attachment_point_id() {
        Some(point_id) if is_hud_point(point_id) => HUD_BOOST_PRIORITY,
        Some(_) => AVATAR_BOOST_PRIORITY,
        None => Priority::IDLE,
    }
}

/// Whether the tracked object `scoped` belongs to a **HUD attachment**: it is
/// itself worn on a HUD point, or it is a linkset child of an object that is (the
/// reference viewer's `getRootEdit()`-based `LLVOVolume::isHUDAttachment`).
///
/// Only an attachment *root* carries the attachment point, so a multi-prim HUD's
/// child prims have to be recognised by walking up to it. Used to keep every part
/// of a HUD out of the world-scene paths — the rigged-mesh bind, which would
/// otherwise skin a HUD mesh onto the wearer's in-world skeleton.
fn in_hud_attachment(state: &ObjectState, scoped: ScopedObjectId) -> bool {
    in_attachment_where(state, scoped, is_hud_point)
}

/// Whether tracked object `scoped` is (part of) an attachment worn on a point
/// `point_matches` accepts, walking up to the linkset root the way
/// [`in_hud_attachment`] does.
fn in_attachment_where(
    state: &ObjectState,
    scoped: ScopedObjectId,
    point_matches: impl Fn(u8) -> bool,
) -> bool {
    let mut current = scoped;
    for _ in 0..MAX_PARENT_WALK {
        let Some(tracked) = state.objects().get(&current) else {
            return false;
        };
        if tracked.attachment_point.is_some_and(&point_matches) {
            return true;
        }
        if tracked.is_root {
            // A linkset root that is not an attachment (or the avatar an attachment
            // hangs off, which is a root object): the chain ends here.
            return false;
        }
        current = tracked.parent;
    }
    false
}

/// Whether `object` — being spawned or rebuilt, so its own tracked entry may not
/// exist yet — is (part of) a HUD attachment: it is worn on a HUD point itself, or
/// it is a linkset child of a root that is. A rigged mesh on a HUD is built as
/// static HUD geometry rather than skinned to a body skeleton it does not have, so
/// the warm-cache mesh build ([`build_object_geometry`]) needs this classification
/// up front (the cold-cache path derives it in [`apply_object_meshes`] via
/// `in_hud_attachment`, once the object is tracked). Its own point is checked
/// directly; a child defers to its linkset root's tracked entry.
fn object_in_hud_attachment(
    state: &ObjectState,
    attachment_point: Option<u8>,
    is_root: bool,
    parent: ScopedObjectId,
) -> bool {
    if attachment_point.is_some_and(is_hud_point) {
        return true;
    }
    if is_root {
        return false;
    }
    in_hud_attachment(state, parent)
}

/// Whether `object` — being spawned or rebuilt, so its own tracked entry may not
/// exist yet — is (part of) any attachment, HUDs included: worn itself, or a
/// linkset child of a root that is. The [`object_in_hud_attachment`] test with
/// every point accepted.
fn object_in_attachment(
    state: &ObjectState,
    attachment_point: Option<u8>,
    is_root: bool,
    parent: ScopedObjectId,
) -> bool {
    if attachment_point.is_some() {
        return true;
    }
    if is_root {
        return false;
    }
    in_attachment_where(state, parent, |_point| true)
}

/// A deferred geometry build waiting on an asset fetch — a mesh object on its
/// `LLMesh` asset, or a sculpted prim on its sculpt map texture — retained so the
/// object's face entities can be spawned (and textured) once the asset decodes.
#[derive(Debug)]
pub enum PendingGeometry {
    /// A mesh object waiting on its mesh asset (built by [`apply_object_meshes`]).
    Mesh(PendingMesh),
    /// A sculpted prim waiting on its sculpt map texture (built by
    /// [`apply_object_sculpts`]).
    Sculpt(PendingSculpt),
    /// A **rigged** mesh whose geometry and skin have decoded but whose skeleton —
    /// its wearer's, or its animated object's control avatar — is not yet
    /// available to bind to (P17.2). Held until the avatar layer's
    /// `apply_rigged_attachments` can resolve it, then built as a `SkinnedMesh`;
    /// or handed back as a static [`Mesh`](Self::Mesh) build when the object
    /// turns out to be bound to neither
    /// ([`PendingBuilds::build_rigged_in_world`]).
    RiggedMesh(PendingRiggedMesh),
}

/// A mesh object's deferred geometry build: the mesh asset key it is waiting on
/// and the object's texture-entry bytes, retained so its submesh entities can be
/// spawned (and textured) once [`MeshManager`] decodes the mesh.
#[derive(Debug)]
pub struct PendingMesh {
    /// The mesh asset key to look the decoded geometry up by.
    key: MeshKey,
    /// The object's raw texture-entry bytes, decoded per-submesh at build time to
    /// texture each face.
    texture_entry: Vec<u8>,
    /// The object's Second Life scale, needed to project planar-texgen faces.
    scale: [f32; 3],
    /// The request-time (base) fetch priority for this object's face textures — a
    /// boost for a worn attachment, else idle (P20.2).
    priority: Priority,
    /// The object-level material-intern inputs, retained because this rebuild
    /// runs without the live [`Object`] at hand.
    intern: MaterialInternContext,
    /// Whether this is a **rigged** mesh that the avatar layer found standing in
    /// the world — neither worn nor part of an animated object — and so is built
    /// as the static mesh its vertices describe, skin block and all.
    ///
    /// That is how the reference draws one: `LLVolumeGeometryManager` treats a
    /// face as rigged only when `!is_animated && skinInfo && isAttachment()` (or
    /// an animated object is playing), and renders every other face of a skinned
    /// volume as ordinary geometry. Without the flag the rigged mesh defers to
    /// the skinned bind, which needs a wearer this object will never have.
    in_world_rig: bool,
}

/// A rigged mesh's deferred skinned build (P17.2): the inputs of its mesh build,
/// retained so its skinned submesh entities can be spawned (and textured) once
/// the skeleton it binds to — its wearer's, or its animated object's control
/// avatar — is available, or handed back to the static mesh path when the avatar
/// layer finds it bound to neither ([`PendingBuilds::build_rigged_in_world`]).
#[derive(Debug)]
pub struct PendingRiggedMesh {
    /// The mesh build inputs, with [`PendingMesh::in_world_rig`] unset.
    mesh: PendingMesh,
}

impl PendingRiggedMesh {
    /// The mesh asset key to look the decoded geometry and skin up by.
    #[must_use]
    pub const fn key(&self) -> MeshKey {
        self.mesh.key
    }

    /// The object's raw texture-entry bytes, decoded per-submesh at build time
    /// to texture each face.
    #[must_use]
    pub fn texture_entry(&self) -> &[u8] {
        &self.mesh.texture_entry
    }
}

/// A rigged mesh's **built** skinned bind: the inputs it was built from, kept
/// so the avatar layer can build it again when what it binds to changes, and
/// the pose slot it was bound under, which is how that change is seen.
///
/// The reference rebuilds a drawable whose linkset changes, so a rigged prim
/// unlinked from an animated object renders as the static mesh it is, and one
/// linked into another follows that one's skeleton. Without these inputs the
/// skinned faces stayed under the old control avatar, posed by its animations
/// wherever the prim now stood.
#[derive(Debug)]
struct SkinnedBuild {
    /// The mesh build inputs, with [`PendingMesh::in_world_rig`] unset.
    mesh: PendingMesh,
    /// The skeleton the faces were bound to: a wearer's or a control avatar's.
    slot: PoseSlotKey,
}

/// A sculpted prim's geometry build inputs: the sculpt map texture key, the
/// sculpt topology byte, and the object's texture-entry bytes, retained so its
/// face entity can be spawned (and textured) once [`TextureManager`] decodes the
/// map — and kept afterwards so [`apply_prim_lod`] can re-stitch the same face at
/// a different [`PrimLod`] as the sculpt's on-screen size changes.
///
/// The same inputs serve both, so this is one type in two slots of
/// [`ObjectBuilds`]: `pending` while the map is still fetching, `sculpt_rebuild`
/// once the face exists.
#[derive(Debug)]
pub struct PendingSculpt {
    /// The sculpt map texture key whose decoded pixels are the geometry input.
    map: TextureKey,
    /// The sculpt type byte (plane / cylinder / sphere / torus topology + the
    /// invert / mirror flags), passed to [`tessellate_sculpt`].
    sculpt_type: u8,
    /// The object's quantized prim shape: a sculpt's surface is laid over its
    /// own path and profile, which decide its faces and texture coordinates.
    shape: PrimShapeParams,
    /// The object's raw texture-entry bytes, decoded at build time to texture the
    /// sculpt's faces.
    texture_entry: Vec<u8>,
    /// The object's Second Life scale, needed to project planar-texgen faces.
    scale: [f32; 3],
    /// The request-time (base) fetch priority for this object's face textures — a
    /// boost for a worn attachment, else idle (P20.2).
    priority: Priority,
    /// The object-level material-intern inputs, retained because this rebuild
    /// runs without the live [`Object`] at hand.
    intern: MaterialInternContext,
}

/// A plain prim's deferred re-tessellation inputs (P21.3): the shape, texture
/// entry, scale, and fetch priority retained so the pixel-area LOD driver can
/// re-tessellate the prim at a different [`PrimLod`] as its on-screen size
/// changes, without needing the live [`Object`] (which the driver does not hold).
///
/// Only a **plain prim** carries this; a sculpt is client-tessellation LOD managed
/// too but rebuilds from its decoded map, so it carries a [`PendingSculpt`]
/// instead (see [`ClientTessellated`]). A mesh comes from fetched geometry blocks
/// and is managed by the mesh store's own level of detail.
#[derive(Debug)]
struct PendingPrim {
    /// The object's quantized prim shape, re-hydrated to a float
    /// [`PrimShapeFloat`] and re-tessellated at the new level on a LOD swap.
    shape: PrimShapeParams,
    /// The object's raw texture-entry bytes, decoded per-face at build time to
    /// texture each re-tessellated face.
    texture_entry: Vec<u8>,
    /// The object's Second Life scale, needed to project planar-texgen faces.
    scale: [f32; 3],
    /// The request-time (base) fetch priority for this object's face textures — a
    /// boost for a worn attachment, else idle (P20.2).
    priority: Priority,
    /// The object-level material-intern inputs, retained because this rebuild
    /// runs without the live [`Object`] at hand.
    intern: MaterialInternContext,
}

/// The [`PrimLod`] a pixel-area-managed plain prim is first tessellated at
/// (P21.3), before the render-priority driver has a camera to size it against —
/// a coarse placeholder the driver upgrades toward the level the prim's on-screen
/// size warrants (mirroring the mesh path's [placeholder block][crate::meshes]).
/// Client tessellation is cheap, but starting coarse keeps a dense region's
/// initial geometry small and only refines the prims the camera looks at.
const INITIAL_MANAGED_PRIM_LOD: PrimLod = PrimLod::Low;

/// The alpha-test cutoff for tree foliage (P26.2): a leaf-card / trunk texel with
/// alpha below this is discarded, clipping each leaf to its shape. Matches the
/// reference viewer's alpha-mask tree rendering (a mid cutoff for crisp cutout
/// edges without eroding the leaf).
const TREE_ALPHA_CUTOFF: f32 = 0.5;

/// A tree's deferred rebuild inputs (P26.2): its species byte and fetch priority,
/// retained so the pixel-area LOD driver can regenerate its geometry at a
/// different `TreeTier` as its on-screen size changes, without the live
/// [`Object`] (which the driver does not hold). The species diffuse texture and
/// geometry parameters are looked up from the species table at rebuild time.
#[derive(Debug)]
struct PendingTree {
    /// The tree species byte (the object's `Data` genome — see
    /// [`tree_species_byte`], *not* `state`), indexing the `LLVOTree` species
    /// table for the diffuse texture and geometry parameters.
    species: u8,
    /// The request-time (base) fetch priority for the species diffuse texture.
    priority: Priority,
}

/// One object's outstanding deferred geometry work, carried on the object entity:
/// the asset fetch its first build is waiting on, and the inputs each of its
/// level-of-detail rebuilds needs to run again without the live [`Object`].
///
/// All four are the *same* object's build state and are re-established together on
/// a re-tessellation, so they are one component rather than four — a
/// re-tessellation states the object's whole outstanding work in a single insert,
/// and cannot leave a stale rebuild input behind by forgetting one of four.
///
/// It is a **component** rather than an entry in a side map keyed by scoped id
/// because the work is a fact about the object that is waiting: it dies when the
/// object's entity does, so no removal path has to say so. That is the whole
/// payoff — the scans below are archetype iteration where they were map iteration,
/// which is a wash, and nothing crosses a crate boundary either way.
#[derive(Debug, Default, Component)]
pub struct ObjectBuilds {
    /// For an object still waiting on an asset fetch to decode (a mesh's `LLMesh`
    /// asset or a sculpt's map texture), the pending build request; `None` once
    /// the geometry is built or for an object whose geometry needs no fetch.
    pending: Option<PendingGeometry>,
    /// For a **built static** (non-rigged, pixel-area LOD managed) mesh object, the
    /// inputs needed to rebuild its submesh entities when the mesh store swaps its
    /// geometry to a different level of detail (P21.2): the mesh key, texture
    /// entry, scale, and fetch priority. `None` for a prim, sculpt, worn rigged
    /// mesh, or a mesh still pending its first decode. Retained so a LOD swap can
    /// despawn the old submeshes and rebuild from the new block.
    mesh_rebuild: Option<PendingMesh>,
    /// For a **plain prim**, the inputs needed to re-tessellate its face entities
    /// when the pixel-area LOD driver picks a different [`PrimLod`] for its
    /// on-screen size (P21.3). `None` for a sculpt (which carries
    /// [`sculpt_rebuild`](Self::sculpt_rebuild) instead), a mesh, or a
    /// non-rendered category.
    prim_rebuild: Option<PendingPrim>,
    /// For a **tree**, the inputs needed to regenerate its geometry when the
    /// pixel-area LOD driver picks a different `TreeTier` for its on-screen size
    /// (P26.2). `None` for a non-tree.
    tree_rebuild: Option<PendingTree>,
    /// For a **built sculpt**, the inputs needed to re-stitch its face when the
    /// pixel-area LOD driver picks a different [`PrimLod`] for its on-screen size.
    /// `None` for a prim, mesh, or a sculpt whose map has not decoded yet — that
    /// one still carries a [`PendingGeometry::Sculpt`], and gets its rebuild
    /// inputs when [`apply_object_sculpts`] builds it.
    sculpt_rebuild: Option<PendingSculpt>,
    /// For a **built skinned** rigged mesh, its build inputs and the skeleton it
    /// was bound to, so it can be built again when its linkset changes under it
    /// ([`PendingBuilds::finish_skinned_build`]). `None` for anything else.
    skinned: Option<SkinnedBuild>,
}

impl ObjectBuilds {
    /// Whether this object has no outstanding build work left at all — the state
    /// an entry is dropped in rather than kept as six `None`s.
    const fn is_empty(&self) -> bool {
        self.pending.is_none()
            && self.mesh_rebuild.is_none()
            && self.prim_rebuild.is_none()
            && self.tree_rebuild.is_none()
            && self.sculpt_rebuild.is_none()
            && self.skinned.is_none()
    }

    /// The pending asset build, read-only — for a diagnostic that must not take
    /// the write access [`PendingBuilds`] holds (and so must not serialise
    /// against every build system). `None` once the geometry is built.
    #[must_use]
    pub const fn pending(&self) -> Option<&PendingGeometry> {
        self.pending.as_ref()
    }

    /// Bring every retained build's material-intern inputs up to `intern`, the
    /// context of the update just applied.
    ///
    /// An update that changes an intern input without re-tessellating — a render
    /// material assigned to the prim, a texture animation started — leaves the
    /// faces as they are, but the retained inputs would still describe the faces
    /// as they were: the next level-of-detail rebuild would build a now PBR face
    /// onto a shared material, register the PBR composition onto the shared
    /// handle, and the detach net would then hand the face a private copy that no
    /// PBR slot knows about, so it drew its Blinn-Phong layer for good.
    fn refresh_intern(&mut self, intern: &MaterialInternContext) {
        let pending = match self.pending.as_mut() {
            Some(PendingGeometry::Mesh(mesh)) => Some(&mut mesh.intern),
            Some(PendingGeometry::Sculpt(sculpt)) => Some(&mut sculpt.intern),
            Some(PendingGeometry::RiggedMesh(rigged)) => Some(&mut rigged.mesh.intern),
            None => None,
        };
        let retained = [
            pending,
            self.mesh_rebuild.as_mut().map(|mesh| &mut mesh.intern),
            self.skinned
                .as_mut()
                .map(|skinned| &mut skinned.mesh.intern),
            self.prim_rebuild.as_mut().map(|prim| &mut prim.intern),
            self.sculpt_rebuild
                .as_mut()
                .map(|sculpt| &mut sculpt.intern),
        ];
        for slot in retained.into_iter().flatten() {
            slot.clone_from(intern);
        }
    }

    /// The client-tessellated rebuild inputs this object holds, if any — what
    /// [`apply_prim_lod`] re-runs at a new level. `None` for a mesh, a tree (which
    /// has its own tier and driver), or anything not tessellated on the CPU.
    const fn client_tessellated(&self) -> Option<ClientTessellated<'_>> {
        if let Some(prim) = self.prim_rebuild.as_ref() {
            return Some(ClientTessellated::Prim(prim));
        }
        if let Some(sculpt) = self.sculpt_rebuild.as_ref() {
            return Some(ClientTessellated::Sculpt(sculpt));
        }
        None
    }
}

/// The client-tessellated geometry an object rebuilds when the pixel-area driver
/// picks a new [`PrimLod`] for it — the two categories whose geometry is produced
/// on the CPU from parameters rather than fetched.
///
/// An object is one or the other, never both: [`ObjectBuilds`] carries
/// `prim_rebuild` for a plain prim and `sculpt_rebuild` for a sculpt, and this is
/// how [`apply_prim_lod`] asks which it is holding.
#[derive(Debug, Clone, Copy)]
enum ClientTessellated<'inputs> {
    /// A plain prim, re-run through the shape sweep at the new level.
    Prim(&'inputs PendingPrim),
    /// A sculpt, re-sampled from its decoded map onto a grid sized for the new
    /// level.
    Sculpt(&'inputs PendingSculpt),
}

/// Every object's outstanding deferred geometry work, reached through the object
/// entities that carry it (`ObjectBuilds`, crate-private).
///
/// This is machinery, not world state: each record holds an in-flight asset fetch
/// or the retained inputs of a level-of-detail rebuild, so it stays in the world
/// crate while [`ObjectState`] describes the scene from below. Making it a
/// component rather than a map keyed by scoped id is what removed the hazard that
/// split introduced — the builds used to die implicitly with the
/// [`TrackedObject`], then had to be forgotten by name on every removal path, and
/// a missed one leaked a record (and its retained texture entry) for an object
/// that no longer existed. Now they die with the entity again.
///
/// The **writes** go through `Commands` rather than this parameter: a record is
/// established for an entity the same `apply_object` call may only just have
/// spawned, and mixing a second command queue into these systems would make the
/// order of an insert against the outer queue's despawn undefined. So
/// `set_object_builds` is a free function taking the caller's own `Commands`, and
/// this parameter carries
/// only the reads and the in-place field updates.
#[derive(SystemParam, Debug)]
pub struct PendingBuilds<'w, 's> {
    /// Every object entity carrying outstanding build work, with the scoped id the
    /// build paths speak.
    builds: Query<'w, 's, (Entity, &'static SceneObject, &'static mut ObjectBuilds)>,
}

impl PendingBuilds<'_, '_> {
    /// The outstanding builds of `entity`, or `None` when it has none.
    fn get(&self, entity: Entity) -> Option<&ObjectBuilds> {
        self.builds
            .get(entity)
            .ok()
            .map(|(_entity, _scene, builds)| builds)
    }

    /// `entity`'s pending asset build, or `None` when it has none outstanding.
    #[must_use]
    pub fn pending(&self, entity: Entity) -> Option<&PendingGeometry> {
        self.get(entity).and_then(|builds| builds.pending.as_ref())
    }

    /// Take `entity`'s pending asset build, leaving its rebuild inputs in place.
    ///
    /// The emptied record is left on the entity rather than removed: the caller may
    /// be about to park a *different* build on it in the same pass (a rigged mesh
    /// re-parks its build for `apply_rigged_attachments`), and a removal queued
    /// through `Commands` would land after that write and silently take it.
    fn take_pending(&mut self, entity: Entity) -> Option<PendingGeometry> {
        let (_entity, _scene, mut builds) = self.builds.get_mut(entity).ok()?;
        builds.pending.take()
    }

    /// Note that `entity`'s pending rigged build has been bound to the skeleton
    /// of `slot`: its inputs move from the pending build to the skinned record,
    /// where [`scoped_skinned`](Self::scoped_skinned) finds them when the
    /// linkset changes. Returns whether a rigged build was pending.
    pub fn finish_skinned_build(&mut self, entity: Entity, slot: PoseSlotKey) -> bool {
        let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) else {
            return false;
        };
        if !matches!(builds.pending, Some(PendingGeometry::RiggedMesh(_))) {
            return false;
        }
        let Some(PendingGeometry::RiggedMesh(PendingRiggedMesh { mesh })) = builds.pending.take()
        else {
            return false;
        };
        builds.skinned = Some(SkinnedBuild { mesh, slot });
        true
    }

    /// Every object whose rigged mesh is built skinned, with the entity carrying
    /// it and the skeleton it was bound to: the set the avatar layer re-checks
    /// for one whose linkset no longer binds it there.
    #[must_use]
    pub fn scoped_skinned(&self) -> Vec<(ScopedObjectId, Entity, PoseSlotKey)> {
        self.builds
            .iter()
            .filter_map(|(entity, scene, builds)| {
                builds
                    .skinned
                    .as_ref()
                    .map(|skinned| (scene.scoped_id, entity, skinned.slot))
            })
            .collect()
    }

    /// Hand `entity`'s built skinned mesh to the static mesh path, because its
    /// linkset now stands in the world (unlinked from its animated object).
    /// Returns the mesh key, which the caller re-queues on
    /// [`PendingDecodedMeshes`] so [`apply_object_meshes`] builds it; `None`
    /// (and nothing changed) when the object has no skinned build. The skinned
    /// faces are the caller's to despawn.
    pub fn build_skinned_in_world(&mut self, entity: Entity) -> Option<MeshKey> {
        let (_entity, _scene, mut builds) = self.builds.get_mut(entity).ok()?;
        let SkinnedBuild { mut mesh, .. } = builds.skinned.take()?;
        mesh.in_world_rig = true;
        let key = mesh.key;
        builds.pending = Some(PendingGeometry::Mesh(mesh));
        Some(key)
    }

    /// Park `entity`'s built skinned mesh on the skinned bind again, because its
    /// linkset now binds it to another skeleton (linked into another animated
    /// object). Returns whether it did. The skinned faces are the caller's to
    /// despawn — the bind spawns its own.
    pub fn rebind_skinned(&mut self, entity: Entity) -> bool {
        let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) else {
            return false;
        };
        let Some(SkinnedBuild { mesh, .. }) = builds.skinned.take() else {
            return false;
        };
        builds.pending = Some(PendingGeometry::RiggedMesh(PendingRiggedMesh { mesh }));
        true
    }

    /// Set `entity`'s pending asset build. A no-op for an object with no record —
    /// every caller has just taken from one, so it is there.
    fn set_pending(&mut self, entity: Entity, pending: PendingGeometry) {
        if let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) {
            builds.pending = Some(pending);
        }
    }

    /// Set `entity`'s static-mesh LOD rebuild inputs, on the same terms as
    /// [`set_pending`](Self::set_pending).
    fn set_mesh_rebuild(&mut self, entity: Entity, rebuild: PendingMesh) {
        if let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) {
            builds.mesh_rebuild = Some(rebuild);
        }
    }

    /// Set `entity`'s sculpt LOD rebuild inputs, on the same terms as
    /// [`set_pending`](Self::set_pending).
    fn set_sculpt_rebuild(&mut self, entity: Entity, rebuild: PendingSculpt) {
        if let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) {
            builds.sculpt_rebuild = Some(rebuild);
        }
    }

    /// Every object whose pending asset build satisfies `wanted`, with the entity
    /// carrying it — snapshotted, so the caller may build (and write back) as it
    /// walks the result.
    pub fn scoped_pending_on(
        &self,
        wanted: impl Fn(&PendingGeometry) -> bool,
    ) -> Vec<(ScopedObjectId, Entity)> {
        self.builds
            .iter()
            .filter(|(_entity, _scene, builds)| builds.pending.as_ref().is_some_and(&wanted))
            .map(|(entity, scene, _builds)| (scene.scoped_id, entity))
            .collect()
    }

    /// Hand `entity`'s pending **rigged** mesh build back to the static mesh
    /// path, because the avatar layer found the object standing in the world
    /// (`PendingMesh::in_world_rig`). Returns the mesh key, which the caller
    /// re-queues on [`PendingDecodedMeshes`] so [`apply_object_meshes`] builds
    /// it; `None` (and nothing changed) when the object has no rigged build
    /// pending.
    pub fn build_rigged_in_world(&mut self, entity: Entity) -> Option<MeshKey> {
        let (_entity, _scene, mut builds) = self.builds.get_mut(entity).ok()?;
        if !matches!(builds.pending, Some(PendingGeometry::RiggedMesh(_))) {
            return None;
        }
        let Some(PendingGeometry::RiggedMesh(PendingRiggedMesh { mut mesh })) =
            builds.pending.take()
        else {
            return None;
        };
        mesh.in_world_rig = true;
        let key = mesh.key;
        builds.pending = Some(PendingGeometry::Mesh(mesh));
        Some(key)
    }

    /// Every object whose rigged mesh is built — or queued to be built — as
    /// in-world static geometry (`PendingMesh::in_world_rig`), with the entity
    /// carrying it: the set the avatar layer re-checks for one that has since
    /// been worn, or become part of an animated object.
    #[must_use]
    pub fn scoped_in_world_rigged(&self) -> Vec<(ScopedObjectId, Entity)> {
        self.builds
            .iter()
            .filter(|(_entity, _scene, builds)| match builds.pending.as_ref() {
                Some(PendingGeometry::Mesh(pending)) => pending.in_world_rig,
                Some(PendingGeometry::Sculpt(_) | PendingGeometry::RiggedMesh(_)) => false,
                None => builds
                    .mesh_rebuild
                    .as_ref()
                    .is_some_and(|rebuild| rebuild.in_world_rig),
            })
            .map(|(entity, scene, _builds)| (scene.scoped_id, entity))
            .collect()
    }

    /// Undo [`build_rigged_in_world`](Self::build_rigged_in_world): park
    /// `entity`'s in-world rigged mesh on the skinned bind again, because the
    /// object is now worn or animated. Returns whether it did. The static faces
    /// it already built are the caller's to despawn — the skinned build spawns
    /// its own.
    pub fn rebind_in_world_rigged(&mut self, entity: Entity) -> bool {
        let Ok((_entity, _scene, mut builds)) = self.builds.get_mut(entity) else {
            return false;
        };
        let queued = matches!(
            builds.pending.as_ref(),
            Some(PendingGeometry::Mesh(pending)) if pending.in_world_rig
        );
        let built = builds.pending.is_none()
            && builds
                .mesh_rebuild
                .as_ref()
                .is_some_and(|rebuild| rebuild.in_world_rig);
        let mesh = if queued {
            match builds.pending.take() {
                Some(PendingGeometry::Mesh(mesh)) => Some(mesh),
                _other => None,
            }
        } else if built {
            builds.mesh_rebuild.take()
        } else {
            None
        };
        let Some(mut mesh) = mesh else {
            return false;
        };
        mesh.in_world_rig = false;
        builds.pending = Some(PendingGeometry::RiggedMesh(PendingRiggedMesh { mesh }));
        true
    }

    /// Every object that has already built its static mesh from `key` and holds
    /// the inputs to rebuild it at another level of detail — nothing pending, and
    /// retained rebuild inputs naming that key.
    fn scoped_mesh_rebuild_on(&self, key: MeshKey) -> Vec<(ScopedObjectId, Entity)> {
        self.builds
            .iter()
            .filter(|(_entity, _scene, builds)| {
                builds.pending.is_none()
                    && builds
                        .mesh_rebuild
                        .as_ref()
                        .is_some_and(|rebuild| rebuild.key == key)
            })
            .map(|(entity, scene, _builds)| (scene.scoped_id, entity))
            .collect()
    }

    /// Whether any object is waiting on a pending asset build satisfying
    /// `wanted` — the cheap gate in front of a decode-backlog scan.
    fn any_pending_on(&self, wanted: impl Fn(&PendingGeometry) -> bool) -> bool {
        self.builds
            .iter()
            .any(|(_entity, _scene, builds)| builds.pending.as_ref().is_some_and(&wanted))
    }
}

/// State `entity`'s whole outstanding build work — what a (re-)tessellation
/// establishes in one go. An all-resolved record is removed rather than stored, so
/// an object that needs no deferred work carries nothing.
///
/// Through `Commands` rather than [`PendingBuilds`] because the entity may have
/// been spawned by this very call and so is not in any query yet.
fn set_object_builds(entity: Entity, builds: ObjectBuilds, commands: &mut Commands) {
    if builds.is_empty() {
        commands.entity(entity).remove::<ObjectBuilds>();
    } else {
        commands.entity(entity).insert(builds);
    }
}

/// Marker for the per-object **geometry holder** entity — the child of an object
/// entity that carries the object's own faces (and its Second Life scale), spawned
/// in `apply_object`. It lets the physics module (P31.3) find an object's own
/// tessellated geometry to build a shape-aware collider from, without walking into
/// the linkset **child** prims that also parent to the object entity (they have
/// their own holders and scales).
#[derive(Component, Debug)]
pub struct GeometryHolder;

/// The [`PrimLod`] the render-priority driver (P21.3) wants each
/// client-tessellated object — a plain prim or a sculpt — re-tessellated at,
/// keyed by scoped id. The driver ([`drive_render_priority`]) computes an
/// object's level from its on-screen size each throttled pass and writes it here;
/// [`apply_prim_lod`] drains the map and re-tessellates any object whose desired
/// level differs from its current one. Kept separate from [`ObjectState`]
/// because the driver holds no `Commands` / asset resources to rebuild geometry.
///
/// [`drive_render_priority`]: crate::render_priority::drive_render_priority
#[derive(Debug, Resource, Default)]
pub struct PrimLodTargets(pub(crate) HashMap<ScopedObjectId, PrimLod>);

/// The `TreeTier` the render-priority driver (P26.2) wants each tree rendered
/// at, keyed by scoped id — the tree counterpart of [`PrimLodTargets`]. The driver
/// ([`drive_render_priority`]) computes a tree's tier from its on-screen size each
/// throttled pass and writes it here; [`apply_tree_lod`] drains the map and
/// regenerates any tree whose desired tier differs from its current one.
///
/// [`drive_render_priority`]: crate::render_priority::drive_render_priority
#[derive(Debug, Resource, Default)]
pub struct TreeLodTargets(pub(crate) HashMap<ScopedObjectId, TreeTier>);

/// Classify an object from its `pcode` and sculpt/mesh extra parameters.
fn classify(object: &Object) -> ObjectCategory {
    match object.pcode {
        pcode::AVATAR => ObjectCategory::Avatar,
        pcode::PRIMITIVE => match object.extra.sculpt.map(|sculpt| sculpt.texture) {
            Some(SculptOrMeshKey::Mesh(_)) => ObjectCategory::Mesh,
            Some(SculptOrMeshKey::Sculpt(_)) => ObjectCategory::Sculpt,
            None => ObjectCategory::Prim,
        },
        pcode::TREE | pcode::NEW_TREE => ObjectCategory::Tree,
        pcode::GRASS => ObjectCategory::Grass,
        _other => ObjectCategory::Other,
    }
}

/// The Bevy `Transform` for an object entity — position and orientation only,
/// **never scale**.
///
/// A **root** object (no parent) gets a world transform: its region-local
/// position and orientation carried into Bevy's Y-up world by the Second Life →
/// Bevy [basis change](sl_viewer_kit::coords). A **child** (linkset member / attachment)
/// gets a *local* transform in pure Second Life space — its position and
/// rotation are already relative to its parent, whose entity carries the single
/// basis change for the whole subtree.
///
/// The object's scale is deliberately **not** on this entity: linkset children
/// parent to it, and Second Life prims each have an absolute size, whereas Bevy's
/// transform hierarchy multiplies a parent's scale into its children (and shears
/// them when it is non-uniform and they are rotated). The scale lives on a
/// per-object geometry holder ([`geometry_transform`]) that only this object's
/// own faces hang off, so it reaches the geometry but never the child prims.
fn object_transform(object: &Object, is_root: bool, origin: Option<RegionHandle>) -> Transform {
    if is_root {
        // A root is placed in absolute scene space, offset from the origin region
        // by its own region's global metres so a neighbour region's objects land
        // on the right terrain (0 for an object in the root region itself). A
        // linkset child stays parent-relative and gets no offset — its parent
        // root already carries it.
        let offset = region_offset_bevy(object.region_handle, origin);
        let local = sl_to_bevy_vec(&object.motion.position);
        Transform {
            translation: Vec3::new(local.x + offset.x, local.y + offset.y, local.z + offset.z),
            rotation: sl_to_bevy_object_rotation(&object.motion.rotation),
            scale: Vec3::ONE,
        }
    } else {
        Transform {
            translation: local_translation(&object.motion.position),
            rotation: sl_rotation_to_quat(&object.motion.rotation),
            scale: Vec3::ONE,
        }
    }
}

/// Insert or remove the [`WorldRootObject`] re-base marker on `entity` so it
/// carries the marker exactly when the object is a linkset root — see
/// [`recenter_objects`].
fn sync_world_root_marker(entity: Entity, is_root: bool, commands: &mut Commands) {
    if is_root {
        commands.entity(entity).insert(WorldRootObject);
    } else {
        commands.entity(entity).remove::<WorldRootObject>();
    }
}

/// Keep the scene origin on the root region for **world objects**: when the root
/// region changes — a border crossing, or a teleport to an already-connected
/// region — shift every [`WorldRootObject`] by the same `-shift`
/// `recenter_terrain` applies to the camera
/// and terrain, and record the new origin so freshly-streamed objects are placed
/// against it (`object_transform`).
///
/// The origin moved once, so a single uniform delta re-bases every root object
/// regardless of which region it sits in — a root in the region left behind, one
/// in the region entered, and one in a diagonal neighbour all shift by the same
/// vector ([`origin_shift_bevy`]). Only **root** objects carry the marker; a
/// linkset child / attachment is parent-relative, so shifting it too would
/// double-move it.
///
/// This is belt-and-braces with `object_transform`, which already places each
/// arriving update against the current origin: a root receiving a fresh update
/// across the handover re-places itself correctly regardless, so the shift here
/// is what keeps a *static* root (no update across the crossing) in place. The
/// two never fight — the shift adjusts the old transform, and any same-frame
/// update overwrites it wholesale with the absolute-correct pose.
///
/// Runs after `recenter_terrain` (so it reads
/// the same authoritative root the camera/terrain re-based to) and before
/// [`update_objects`] (so a new object this frame is placed against the updated
/// origin).
pub fn recenter_objects(
    identity: Res<SlIdentity>,
    mut state: ResMut<ObjectState>,
    mut roots: Query<&mut Transform, With<WorldRootObject>>,
) {
    let Some(root) = identity.region_handle else {
        return;
    };
    match state.origin {
        // Unchanged origin: nothing to re-base.
        Some(current) if current == root => {}
        Some(previous) => {
            let shift = origin_shift_bevy(previous, root);
            for mut transform in &mut roots {
                // Per-component (not the `glam` vector operator) to stay clear of
                // the workspace `arithmetic_side_effects` lint, matching
                // `recenter_terrain`.
                transform.translation.x -= shift.x;
                transform.translation.y -= shift.y;
                transform.translation.z -= shift.z;
            }
            state.origin = Some(root);
        }
        // First region learned (login): anchor the origin without shifting.
        None => state.origin = Some(root),
    }
}

/// The object's Second Life scale as the local [`Transform`] of its geometry
/// holder — a child of the object entity that carries the object's faces, so the
/// scale is applied to the geometry in the object's own local frame (after the
/// object's rotation, before nothing else) without propagating down the linkset
/// to child prims. See `object_transform` for why the scale is kept off the
/// object entity itself.
const fn geometry_transform(object: &Object) -> Transform {
    Transform::from_scale(Vec3::new(object.scale.x, object.scale.y, object.scale.z))
}

/// The geometry-holder transform for an object of `category` (P26.2). Ordinary
/// objects use the anisotropic per-axis [`geometry_transform`] scale; a **tree**
/// instead reproduces the reference viewer's tree placement, which its generated
/// geometry (in unit-outer-scale Second Life space) needs applied here:
///
/// - a **uniform** scale of `scale.length() * 0.05` (`LLVOTree`'s
///   `radius = getScale().magVec() * 0.05`) — a tree's size tracks the *magnitude*
///   of its scale vector, not its per-axis components;
/// - a fixed 90° yaw about Second Life Z (`LLQuaternion(90°, (0,0,1))`), applied
///   here (in the object's local frame) before the object's own rotation on the
///   object entity;
/// - a small `-0.1 m` Z nudge that plants the trunk base slightly underground
///   (the reference's `pos.z - 0.1` translation).
fn holder_transform(object: &Object, category: ObjectCategory) -> Transform {
    // A flexi prim's geometry is baked in absolute metres by the chain simulation
    // (P32.2, like grass), so — unlike a rigid prim — its holder applies no scale;
    // a non-uniform scale here would shear the bent cross-section.
    if object.extra.flexible.is_some() {
        return Transform::IDENTITY;
    }
    match category {
        ObjectCategory::Tree => {
            let scale_length = Vec3::new(object.scale.x, object.scale.y, object.scale.z).length()
                * TREE_RADIUS_SCALE_FACTOR;
            Transform {
                translation: Vec3::new(0.0, 0.0, -0.1),
                rotation: Quat::from_rotation_z(TREE_YAW_DEGREES.to_radians()),
                scale: Vec3::splat(scale_length),
            }
        }
        // A grass clump's blade geometry is generated in absolute metres with the
        // object scale already folded into the blade-centre spread (P26.3), so —
        // unlike every other category — the holder applies **no** scale (an
        // identity transform), lest the clump be scaled twice.
        ObjectCategory::Grass => Transform::IDENTITY,
        ObjectCategory::Prim
        | ObjectCategory::Sculpt
        | ObjectCategory::Mesh
        | ObjectCategory::Avatar
        | ObjectCategory::Other => geometry_transform(object),
    }
}

/// A child's parent-relative position as a Bevy `Vec3`, kept in pure Second Life
/// space (no axis swap): the parent entity carries the single basis change for
/// the whole linkset subtree.
const fn local_translation(position: &Vector) -> Vec3 {
    Vec3::new(position.x, position.y, position.z)
}

/// One buffered object-stream event awaiting processing under the per-frame spawn
/// budget (see [`PendingObjectEvents`]). Upsert snapshots live out-of-line in
/// [`PendingObjectEvents::payloads`] so a newer snapshot for a still-queued
/// object can replace the queued one in place.
#[derive(Debug)]
enum PendingObjectEvent {
    /// An `ObjectAdded` / `ObjectUpdated`: (re)apply the object — spawn, move, or
    /// reshape — from its oldest queued snapshot in
    /// [`PendingObjectEvents::payloads`].
    Upsert(ScopedObjectId),
    /// An `ObjectRemoved`: despawn the object and its tracked subtree.
    Remove(ScopedObjectId),
}

/// The FIFO backlog of object-stream events, drained front-to-back by
/// [`update_objects`] at up to [`MeshUploadBudget`] geometry-builds per frame so a
/// region-rez burst does not spawn every object (and build every face material) in
/// one frame. Kept in strict arrival order, so a linkset's root still spawns before
/// its children and an update / remove still lands after the add it targets — exactly
/// as inline processing did, just spread across frames.
///
/// Repeated updates for one object **coalesce**: every `ObjectAdded` /
/// `ObjectUpdated` carries a full merged snapshot (`sl-proto`'s
/// `upsert_object` re-emits the whole cached object), so an update arriving
/// for an object whose newest queued event is a still-undrained upsert just
/// replaces that queued snapshot — one build from the newest data instead of
/// one per update, at the original queue position (ordering intact). An
/// upsert queued behind a remove for the same id never merges across it.
#[derive(Debug, Resource, Default)]
pub struct PendingObjectEvents {
    /// Events not yet processed, oldest at the front.
    queue: VecDeque<PendingObjectEvent>,
    /// The queued upsert snapshots, per object in queue order (front =
    /// oldest). Almost always one element; only an upsert → remove → upsert
    /// interleave for one id holds two.
    payloads: HashMap<ScopedObjectId, VecDeque<Box<Object>>>,
    /// How many removes are queued per object id — an upsert only coalesces
    /// into the previous one when no remove sits between them.
    queued_removes: HashMap<ScopedObjectId, usize>,
}

impl PendingObjectEvents {
    /// How many object events are queued and not yet folded into the scene.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Buffer an upsert, coalescing it into the object's newest still-queued
    /// snapshot where ordering allows (see the type docs).
    fn push_upsert(&mut self, object: &Object) {
        let scoped = object.scoped_id();
        if !self.queued_removes.contains_key(&scoped)
            && let Some(slots) = self.payloads.get_mut(&scoped)
            && let Some(back) = slots.back_mut()
        {
            **back = object.clone();
            return;
        }
        self.payloads
            .entry(scoped)
            .or_default()
            .push_back(Box::new(object.clone()));
        self.queue.push_back(PendingObjectEvent::Upsert(scoped));
    }

    /// Buffer a remove.
    fn push_remove(&mut self, scoped: ScopedObjectId) {
        let count = self.queued_removes.entry(scoped).or_insert(0);
        *count = count.saturating_add(1);
        self.queue.push_back(PendingObjectEvent::Remove(scoped));
    }

    /// Drop the whole backlog — a distant teleport purged the scene, so any
    /// buffered upsert / remove targets a now-gone (old-region local-id) object.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.payloads.clear();
        self.queued_removes.clear();
    }
}

impl WorldScoped for PendingObjectEvents {
    fn purge_world(&mut self, _purge: WorldPurge, _commands: &mut Commands) {
        // The backlog's deferred *builds* are components on the entities
        // `ObjectState`'s own purge despawns, so they go with them; this drops
        // the queued events themselves.
        self.clear();
    }
}

/// Take the oldest queued upsert snapshot for `scoped` (see
/// [`PendingObjectEvents::payloads`]), dropping the id's slot once emptied.
fn pop_upsert_payload(
    payloads: &mut HashMap<ScopedObjectId, VecDeque<Box<Object>>>,
    scoped: ScopedObjectId,
) -> Option<Box<Object>> {
    let slots = payloads.get_mut(&scoped)?;
    let object = slots.pop_front();
    if slots.is_empty() {
        let _empty = payloads.remove(&scoped);
    }
    object
}

/// The most decoded keys [`apply_object_meshes`] / [`apply_object_sculpts`]
/// pop per frame: each popped key costs one scan of the tracked-object map
/// even when nothing is pending on it (most `TextureDecoded` ids are ordinary
/// face textures, not sculpt maps), so the scans are capped separately from
/// the build budget.
const GEOMETRY_APPLY_SCAN_CAP: usize = 64;

/// The outcome of examining one LOD target in [`retain_lod_budgeted`].
enum LodOutcome {
    /// Resolved or irrelevant (object gone, wrong kind, or already at the
    /// desired level) — drop the target, free (no budget charged).
    Resolved,
    /// A genuine re-tessellation was performed — drop the target, one unit spent.
    Rebuilt,
    /// Out of budget this frame — keep the target for a later frame.
    Deferred,
}

/// Budgeted `retain` over a LOD target map. For each `(key, value)`, `apply` is
/// given the budget still remaining this frame and returns whether it was a free
/// skip ([`LodOutcome::Resolved`]), did a budgeted rebuild
/// ([`LodOutcome::Rebuilt`], allowed only while `remaining > 0`), or must wait
/// ([`LodOutcome::Deferred`]). Resolved and Rebuilt targets are removed; Deferred
/// targets are kept for the next frame. Returns the number of rebuilds performed.
///
/// Unlike [`drain_budgeted`], the target set is a `HashMap` keyed by
/// [`ScopedObjectId`], so it is **already deduplicated per object** — a re-insert
/// for the same object overwrites its desired level, and `drive_render_priority`
/// visits each object at most once per tick — so there is no duplicate LOD apply
/// to guard against and no FIFO to preserve. Iteration order does not matter:
/// any target left un-applied is re-derived on the next tick.
fn retain_lod_budgeted<K: Copy + Eq + std::hash::Hash, V: Copy>(
    map: &mut HashMap<K, V>,
    budget: usize,
    mut apply: impl FnMut(K, V, usize) -> LodOutcome,
) -> usize {
    let mut builds = 0usize;
    map.retain(|&key, &mut value| {
        let remaining = budget.saturating_sub(builds);
        match apply(key, value, remaining) {
            LodOutcome::Resolved => false,
            LodOutcome::Rebuilt => {
                builds = builds.saturating_add(1);
                false
            }
            LodOutcome::Deferred => true,
        }
    });
    builds
}

/// Decoded mesh keys awaiting application by [`apply_object_meshes`], deduped
/// — a key already queued absorbs later decode events (the apply always reads
/// the store's current block).
#[derive(Debug, Resource, Default)]
pub struct PendingDecodedMeshes {
    /// Keys not yet applied, oldest at the front.
    queue: VecDeque<MeshKey>,
    /// The queued keys, for O(1) dedup.
    queued: HashSet<MeshKey>,
}

impl PendingDecodedMeshes {
    /// How many decoded meshes still await their geometry build.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Queue `key` for [`apply_object_meshes`] again, as though it had just
    /// decoded — for a build parked on an already-decoded mesh after its decode
    /// was applied ([`PendingBuilds::build_rigged_in_world`]). A no-op when the
    /// key is already queued.
    pub fn requeue(&mut self, key: MeshKey) {
        if self.queued.insert(key) {
            self.queue.push_back(key);
        }
    }
}

/// Decoded texture keys awaiting the sculpt-build check by
/// [`apply_object_sculpts`], deduped (see [`PendingDecodedMeshes`]). Most
/// entries are ordinary face textures that no sculpt waits on; they drain as
/// free scans under `GEOMETRY_APPLY_SCAN_CAP`.
#[derive(Debug, Resource, Default)]
pub struct PendingDecodedSculpts {
    /// Keys not yet checked, oldest at the front.
    queue: VecDeque<TextureKey>,
    /// The queued keys, for O(1) dedup.
    queued: HashSet<TextureKey>,
}

impl PendingDecodedSculpts {
    /// How many decoded sculpt maps still await their check.
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

/// Process queued items front-to-back, calling `process` on each; `process` returns
/// `true` when the item did a geometry build (the budgeted work). The drain stops
/// once `budget` builds have happened, leaving the rest queued for a later frame.
/// Cheap items (`process` returns `false` — a move, a remove) are free and processed
/// until the next build, so the backlog never stalls behind them. Strict FIFO, so
/// arrival order is preserved across frames. Returns the number of builds performed.
/// Testable core of [`update_objects`]'s spawn budgeting.
fn drain_budgeted<T>(
    queue: &mut VecDeque<T>,
    budget: usize,
    mut process: impl FnMut(T) -> bool,
) -> usize {
    let mut builds = 0;
    while builds < budget {
        let Some(item) = queue.pop_front() else {
            break;
        };
        if process(item) {
            builds = builds.saturating_add(1);
        }
    }
    builds
}

/// Fold the object event stream into the scene graph: spawn / update / despawn
/// entities, classify them, keep their transforms current, and maintain linkset
/// parenting — draining any earlier-frame backlog first, then applying new events
/// inline (no clone) while the queue is empty and the [`MeshUploadBudget`] holds, else
/// buffering the overflow into [`PendingObjectEvents`] for a later frame.
pub fn update_objects(
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<ObjectState>,
    faces: FaceIds,
    mut derender: ResMut<sl_viewer_world_api::DerenderList>,
    mut pending: ResMut<PendingObjectEvents>,
    mut mesh_budget: ResMut<MeshUploadBudget>,
    mut stores: GeometryStores,
) {
    let build = &mut stores.build();
    // Object spawns draw from the shared per-frame mesh-upload lane, in schedule
    // order with the other mesh-inserting systems — seed a local counter from what
    // the lane has left and write the remainder back so later systems see it spent.
    let mut budget = mesh_budget.remaining;
    // 1. Drain any backlog carried over from earlier frames first (FIFO), so new
    //    events never jump ahead of it. Only a spawn / re-tessellation (`apply_object`
    //    returns `true`) costs budget; a move or remove is free.
    let drained = {
        let PendingObjectEvents {
            queue,
            payloads,
            queued_removes,
        } = &mut *pending;
        drain_budgeted(queue, budget, |event| match event {
            PendingObjectEvent::Upsert(scoped) => {
                let Some(object) = pop_upsert_payload(payloads, scoped) else {
                    warn!("queued upsert for {scoped:?} had no snapshot (coalescing bug)");
                    return false;
                };
                // The object may have been derendered while it sat in the
                // backlog — or the blacklist read at login after it queued;
                // drop it here too, not just at the new-event gate.
                let parent = (object.parent_id.get() != 0).then(|| object.scoped_parent_id());
                if derender.suppresses_queued(scoped, object.full_id.uuid(), parent) {
                    return false;
                }
                apply_object(&mut state, &object, &faces, build)
            }
            PendingObjectEvent::Remove(scoped) => {
                if let Some(count) = queued_removes.get_mut(&scoped) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        let _empty = queued_removes.remove(&scoped);
                    }
                }
                let _removed = state.remove_object(scoped, build.commands);
                false
            }
        })
    };
    budget = budget.saturating_sub(drained);
    // 2. Process new events in arrival order: while the backlog is fully drained and
    //    budget remains, apply them **inline without cloning**; once the budget is
    //    spent (or any backlog remains) buffer the rest — only the overflow is cloned.
    //    Strict FIFO holds because the moment one event is buffered, `queue.is_empty()`
    //    is false and every later event is buffered too.
    for event in events.read() {
        // A derendered object (`viewer-derender-blacklist`) — and anything
        // hanging off one, which the suppression index folds in — is dropped
        // here, before it is applied or even buffered: no mesh is tessellated,
        // no texture requested, no material built. The reference refuses at the
        // same point (`LLViewerObjectList::createObject`).
        if let SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) =
            &event.0
            && derender.is_suppressed(object.scoped_id())
        {
            continue;
        }
        if pending.queue.is_empty() && budget > 0 {
            let built = match &event.0 {
                SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) => {
                    apply_object(&mut state, object, &faces, build)
                }
                SlSessionEvent::ObjectRemoved { local_id, .. } => {
                    let _removed = state.remove_object(*local_id, build.commands);
                    false
                }
                _other => false,
            };
            if built {
                budget = budget.saturating_sub(1);
            }
        } else {
            match &event.0 {
                SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) => {
                    // Cloned only now, on the overflow; a snapshot already
                    // queued for this object is replaced in place instead.
                    pending.push_upsert(object);
                }
                SlSessionEvent::ObjectRemoved { local_id, .. } => {
                    pending.push_remove(*local_id);
                }
                _other => {}
            }
        }
    }
    // Hand the unspent remainder back to the shared lane for the later mesh systems.
    mesh_budget.remaining = budget;
}

/// Rebuild every face `@setcam_textures` draws differently when the forced
/// texture comes, goes or changes — the reference's
/// `setAllObjectDefaultTextures` / `setAllObjectPBRDefaultTextures` pass over
/// every object.
///
/// A face's material is composed once and interned, so nothing redraws it on
/// its own. Every tracked object that is not worn and has faces is marked in
/// [`ObjectState`] and re-emitted from the session's own object cache
/// ([`Command::ResendCachedObjects`](sl_client_bevy::Command::ResendCachedObjects),
/// no wire traffic): its update then rebuilds its faces as a retexture would,
/// with the texture now in force, through the same budgeted path. The glTF
/// faces among them follow, because a rebuilt face re-registers its render
/// material. Worn objects are not touched; the reference leaves attachments
/// alone.
pub fn retexture_on_forced_texture_change(
    overrides: Option<Res<RlvRenderOverrides>>,
    mut state: ResMut<ObjectState>,
    mut commands: MessageWriter<sl_client_bevy::SlCommand>,
    mut drawn_with: Local<Option<TextureKey>>,
) {
    let forced = overrides
        .as_deref()
        .and_then(|overrides| overrides.forced_texture);
    if *drawn_with == forced {
        return;
    }
    *drawn_with = forced;
    let local_ids = state.mark_retexture_unworn();
    info!(
        forced = ?forced.map(|texture| texture.uuid()),
        objects = local_ids.len(),
        "the RLV forced texture changed; redrawing every object not worn"
    );
    if !local_ids.is_empty() {
        commands.write(sl_client_bevy::SlCommand(
            sl_client_bevy::Command::ResendCachedObjects { local_ids },
        ));
    }
}

/// A scale component (metres) above this is unusual for ordinary content and
/// flagged by [`log_suspicious_objects`] — a megaprim, a region-surround shell,
/// or a wrongly sized render.
const SUSPICIOUS_SCALE_M: f32 = 16.0;

/// A region-local Z (metres) above this is "up in the sky" — a skybox or sky
/// platform, flagged by [`log_suspicious_objects`].
const SUSPICIOUS_HEIGHT_M: f32 = 500.0;

/// Diagnostic (opt-in via the `SL_VIEWER_LOG_OBJECTS` env var): logs each object
/// whose scale or height is out of the ordinary — big enough to read as
/// "region-sized" or high enough to be a skybox — so a live session can tell a
/// genuinely large/high object (which a reference viewer would draw-distance
/// cull, not misplace) from a wrongly parsed or wrongly scaled one. Each object is
/// logged once per full id.
///
/// The distinction it draws: if the flagged objects sit at plausible sky
/// positions with sane (if large) scales, the viewer is simply not culling by
/// distance the way a reference viewer does (empty OpenSim has none, so it never
/// showed); if they carry impossible scales/positions, a decode is wrong.
pub(crate) fn log_suspicious_objects(
    mut events: MessageReader<SlEvent>,
    mut seen: Local<std::collections::HashSet<Uuid>>,
    mut enabled: Local<Option<bool>>,
) {
    // Resolve the env gate once and cache it (a `Local` persists across runs).
    let on = *enabled.get_or_insert_with(|| std::env::var_os("SL_VIEWER_LOG_OBJECTS").is_some());
    if !on {
        return;
    }
    for event in events.read() {
        let (SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)) =
            &event.0
        else {
            continue;
        };
        let scale = &object.scale;
        let position = &object.motion.position;
        let big = scale.x.abs() > SUSPICIOUS_SCALE_M
            || scale.y.abs() > SUSPICIOUS_SCALE_M
            || scale.z.abs() > SUSPICIOUS_SCALE_M;
        let high = position.z > SUSPICIOUS_HEIGHT_M || position.z < -100.0;
        let off_region =
            !(-64.0..=320.0).contains(&position.x) || !(-64.0..=320.0).contains(&position.y);
        if !(big || high || off_region) {
            continue;
        }
        if !seen.insert(object.full_id.uuid()) {
            continue;
        }
        let kind = match classify(object) {
            ObjectCategory::Prim => "prim",
            ObjectCategory::Mesh => "mesh",
            ObjectCategory::Sculpt => "sculpt",
            ObjectCategory::Avatar => "avatar",
            ObjectCategory::Tree => "tree",
            ObjectCategory::Grass => "grass",
            ObjectCategory::Other => "other",
        };
        warn!(
            "suspicious object {} pcode={} kind={kind} parent={} scale=({:.2},{:.2},{:.2}) \
             pos=({:.1},{:.1},{:.1}) big={big} high={high} off_region={off_region}",
            object.full_id,
            object.pcode,
            object.parent_id.get(),
            scale.x,
            scale.y,
            scale.z,
            position.x,
            position.y,
            position.z,
        );
    }
}

/// The crosshair pick tool's own scheduling (press **`P`**), plus the object
/// diagnostics gated on `SL_VIEWER_LOG_OBJECTS`.
///
/// Both read a key or the object mirror and nothing above this crate, so which
/// gate they carry is this module's business rather than the viewer's.
#[derive(Debug, Default)]
pub struct ObjectDiagnosticsPlugin;

impl Plugin for ObjectDiagnosticsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, pick_object.run_if(world_has_keyboard));
        if std::env::var_os("SL_VIEWER_LOG_OBJECTS").is_some() {
            app.add_systems(Update, log_suspicious_objects);
        }
    }
}

/// The texture state the crosshair pick tool reports on: the manager, for a
/// texture's level-of-detail bookkeeping, and the decoded store the pixel
/// dimensions are read from.
///
/// Bundled into one `SystemParam` because a Bevy system takes at most sixteen
/// parameters, and the pick tool reads very nearly everything in the scene.
#[derive(SystemParam, Debug)]
pub(crate) struct PickTextures<'w> {
    /// The fetch manager, for the level-of-detail snapshot.
    manager: Res<'w, TextureManager>,
    /// The decoded images the snapshot's dimensions come from.
    store: Res<'w, DecodedTextures>,
}

/// What the crosshair probe reports about the **object** it hit, bundled as one
/// [`SystemParam`].
#[derive(Debug, SystemParam)]
pub(crate) struct PickedObject<'w, 's> {
    /// Object identities, to name the object and its linkset root.
    scene: Query<'w, 's, &'static SceneObject>,
    /// The probe's own identity record: full id, asset, scale, position.
    infos: Query<'w, 's, &'static ObjectDebugInfo>,
    /// The light block, reported when the object carries one.
    lights: Query<'w, 's, &'static ObjectLight>,
    /// The texture-animation block, likewise.
    tex_anims: Query<'w, 's, &'static ObjectTextureAnimation>,
    /// World transforms, for the reported world position.
    globals: Query<'w, 's, &'static GlobalTransform>,
    /// Parent links, to walk a hit face up to its object.
    parents: Query<'w, 's, &'static ChildOf>,
}

/// What the crosshair probe reports about the **face** it hit, bundled as one
/// [`SystemParam`].
#[derive(SystemParam)]
pub(crate) struct PickedFace<'w, 's> {
    /// The face's own components, plus whether it is actually shown: the
    /// fully-transparent cull hides a face, and a probe that could not say so
    /// would read as a renderer bug rather than as the cull doing its job.
    debug: Query<
        'w,
        's,
        (
            &'static PrimFaceEntity,
            &'static FaceTextureDebug,
            &'static InheritedVisibility,
            Has<TransparencyCulled>,
        ),
    >,
    /// The face's material handle.
    handles: Query<'w, 's, &'static MeshMaterial3d<FaceMaterial>>,
    /// The composed materials the handle resolves to.
    materials: Res<'w, Assets<FaceMaterial>>,
    /// The legacy (Blinn-Phong) materials a face's bump / specular come from.
    legacy: Res<'w, LegacyMaterialManager>,
    /// The texture fetch state and decoded images, for the level-of-detail line.
    textures: PickTextures<'w>,
    /// The decoded-mesh store, for the mesh's own level-of-detail line.
    mesh_manager: Res<'w, MeshManager>,
}

/// Crosshair pick tool (press **`P`**): casts a ray straight out of the camera
/// and logs the object under the centre of the screen — its full id, mesh/sculpt
/// asset id, kind, scale, and Second Life position — so a wrongly rendered object can
/// be identified by looking at it rather than by trawling the object stream. Aim
/// the middle of the window at the object and press the key; the `asset` id is the
/// mesh/sculpt to fetch and decode offline when its geometry looks wrong.
///
/// It also logs the live level of detail under the crosshair: the diffuse
/// texture's current discard level (P21.1) and, for a mesh, its decoded geometry
/// LOD (P21.2). Aim at a face and press the key while walking toward it to confirm
/// the discard level falls (finer) and the mesh LOD rises as it should.
pub(crate) fn pick_object(
    keyboard: Res<ButtonInput<KeyCode>>,
    // `ViewerCamera`, not `Camera3d`: the probe-capture cameras (P33.2) also carry
    // `Camera3d`, and `single()` fails once more than one matches.
    camera: Query<&GlobalTransform, With<ViewerCamera>>,
    mut ray_cast: MeshRayCast,
    hit_object: PickedObject,
    hit_face: PickedFace,
    state: Res<ObjectState>,
) {
    if !keyboard.just_pressed(KeyCode::KeyP) {
        return;
    }
    let camera = match camera.single() {
        Ok(camera) => camera,
        Err(error) => {
            warn!("pick: expected exactly one 3D camera ({error})");
            return;
        }
    };
    let ray = Ray3d::new(camera.translation(), camera.forward());
    // Skip the decorations another crate parents **onto** a face — the selection
    // outline, the drag-drop highlight, the face cursor. Each is a child of the
    // face it decorates and is drawn slightly proud of it, so on a *selected*
    // object the ray struck the overlay every time: the probe then found no
    // `PrimFaceEntity` on the hit and reported the object identity with none of
    // the per-face lines, which are the whole point of aiming at a face.
    // Recognised by shape rather than by a marker component, since the crates
    // that spawn them depend on this one.
    let not_a_face_decoration = |entity: Entity| {
        !hit_object
            .parents
            .get(entity)
            .is_ok_and(|child_of| hit_face.debug.contains(child_of.parent()))
    };
    let settings = MeshRayCastSettings::default()
        // Reach a face the fully-transparent cull hid, and say so below rather
        // than silently reporting whatever stands behind it — "this face is
        // hidden" is one of the answers the probe exists to give.
        .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Any)
        .with_filter(&not_a_face_decoration);
    let hits = ray_cast.cast_ray(ray, &settings);
    let Some((entity, hit)) = hits.first() else {
        warn!("pick: nothing under the crosshair (aim at a surface and press P)");
        return;
    };
    // The ray strikes a face/submesh child entity: report that exact face's
    // texture placement (the ground truth for a texture-mapping bug) before
    // walking up to the object identity. The face index is retained so the
    // object's texture animation (P28.1), reported below, can say whether it
    // targets this particular face.
    let mut picked_face: Option<PrimFaceId> = None;
    if let Ok((face, FaceTextureDebug(tf), shown, culled)) = hit_face.debug.get(*entity) {
        picked_face = Some(face.face_id);
        warn!(
            "pick face {}: texture={} repeats=({:.3},{:.3}) offset=({:.3},{:.3}) \
             rot={:.3}rad media_flags=0x{:02x} texgen=0x{:02x} planar={} \
             color=[{},{},{},{}] glow={:.3} material_id={:?}",
            face.face_id.get(),
            tf.texture_id,
            tf.scale_s,
            tf.scale_t,
            tf.offset_s,
            tf.offset_t,
            tf.rotation,
            tf.media_flags,
            tf.tex_gen(),
            tf.is_planar_texgen(),
            tf.color[0],
            tf.color[1],
            tf.color[2],
            tf.color[3],
            tf.glow,
            tf.material_id,
        );
        // The face's *resolved* render alpha state plus the fetched legacy
        // material's alpha fields (R25): together they pin an opaque-vs-blend
        // divergence to the TE tint, the legacy override, or a missing
        // `RenderMaterials` fetch.
        //
        // `culled` is why it is not drawn: the transparency gate hid it (the tint
        // for a legacy face, the composed base colour for a PBR one). `shown`
        // without `culled` means something *else* hid it — a derender, a hidden
        // ancestor — which is a different bug entirely.
        if let Ok(material) = hit_face.handles.get(*entity)
            && let Some(standard) = hit_face.materials.get(&material.0)
        {
            warn!(
                "pick face render: alpha_mode={:?} base_color_alpha={:.3} unlit={} \
                 textured={} shown={} culled={culled} fully_transparent={}",
                standard.base.alpha_mode,
                standard.base.base_color.alpha(),
                standard.base.unlit,
                standard.base.base_color_texture.is_some(),
                shown.get(),
                is_fully_transparent(tf),
            );
        }
        if let Some(material_id) = tf.material_id {
            match hit_face.legacy.decoded_material(&material_id) {
                Some(fetched) => warn!(
                    "pick face legacy material {material_id}: diffuse_alpha_mode={} \
                     alpha_mask_cutoff={} normal_map={} specular_map={}",
                    fetched.diffuse_alpha_mode,
                    fetched.alpha_mask_cutoff,
                    fetched.normal_map.uuid(),
                    fetched.specular_map.uuid(),
                ),
                None => warn!(
                    "pick face legacy material {material_id}: not fetched/decoded \
                     (RenderMaterials fetch missing or still in flight)"
                ),
            }
        }
        // The live level-of-detail of the face's diffuse texture (P21.1): its
        // current discard level should *fall* (toward 0 = full resolution) as the
        // camera moves toward the face. Aim and press the pick key while walking in
        // to confirm the texture actually refines.
        match hit_face
            .textures
            .manager
            .lod_debug(tf.texture_id, &hit_face.textures.store)
        {
            Some(lod) => warn!(
                "pick texture {}: discard={} current={}x{} native={:?} header_native={:?} managed={}",
                tf.texture_id,
                lod.discard.get(),
                lod.width,
                lod.height,
                lod.native,
                lod.header_native,
                lod.managed,
            ),
            None => warn!(
                "pick texture {}: not decoded yet (still fetching or no texture)",
                tf.texture_id,
            ),
        }
    }
    // The ray strikes a face/submesh child entity; walk up the linkset to the
    // object root that carries the identity component.
    let mut current = *entity;
    loop {
        if let Ok(info) = hit_object.infos.get(current) {
            let kind = hit_object
                .scene
                .get(current)
                .map_or("?", |scene| match scene.category {
                    ObjectCategory::Prim => "prim",
                    ObjectCategory::Mesh => "mesh",
                    ObjectCategory::Sculpt => "sculpt",
                    ObjectCategory::Avatar => "avatar",
                    ObjectCategory::Tree => "tree",
                    ObjectCategory::Grass => "grass",
                    ObjectCategory::Other => "other",
                });
            // The object entity's actual world scale — if it is much larger than
            // `scale` below, the linkset root's scale is wrongly propagating to
            // this child (Bevy composes parent scale; Second Life does not).
            let world_scale = hit_object
                .globals
                .get(current)
                .map(|global| global.to_scale_rotation_translation().0);
            warn!(
                "pick: {kind} full_id={} asset={:?} scale=({:.2},{:.2},{:.2}) \
                 world_scale={:?} pos=({:.1},{:.1},{:.1}) hit_dist={:.2}m shape={:?}",
                info.full_id(),
                info.render_asset(),
                info.scale()[0],
                info.scale()[1],
                info.scale()[2],
                world_scale,
                info.position()[0],
                info.position()[1],
                info.position()[2],
                hit.distance,
                info.shape(),
            );
            // The live mesh level of detail (P21.2): for a mesh object, its decoded
            // geometry block should move toward `High` as the camera approaches. A
            // boosted (worn attachment) mesh stays at the finest level and is not
            // LOD managed.
            if matches!(hit_object.scene.get(current), Ok(obj) if obj.category == ObjectCategory::Mesh)
                && let Some(asset) = info.render_asset()
                && let Some((lod, managed)) = hit_face.mesh_manager.lod_debug(MeshKey::from(asset))
            {
                warn!("pick mesh {asset}: lod={lod:?} managed={managed}");
            }
            // The live prim level of detail (P21.3): for a plain prim, its current
            // tessellation level should move toward `High` as the camera
            // approaches. Aim at a prim face and press the pick key while walking
            // in to confirm it refines.
            if let Ok(obj) = hit_object.scene.get(current)
                && obj.category == ObjectCategory::Prim
                && let Some(tracked) = state.objects().get(&obj.scoped_id)
            {
                warn!("pick prim {}: lod={:?}", info.full_id(), tracked.prim_lod);
            }
            // The ingested light block (P25.1): a light-source prim reports its
            // decoded colour / intensity / radius / falloff and, for a spotlight,
            // its projector texture + cone params — the ground truth for the
            // P25.2 render pass.
            if let Ok(light) = hit_object.lights.get(current) {
                let emitted = light.effective_linear_color();
                warn!(
                    "pick light {}: spotlight={} linear_color=[{:.3},{:.3},{:.3}] \
                     intensity={:.3} emitted=[{:.3},{:.3},{:.3}] radius={:.2}m \
                     falloff={:.2} cutoff={:.1}deg projection={:?}",
                    info.full_id(),
                    light.is_spotlight(),
                    light.linear_color[0],
                    light.linear_color[1],
                    light.linear_color[2],
                    light.intensity,
                    emitted[0],
                    emitted[1],
                    emitted[2],
                    light.radius,
                    light.falloff,
                    light.cutoff,
                    light.projection,
                );
            }
            // The ingested texture animation (P28.1): a prim running
            // `llSetTextureAnim` reports its decoded mode / frame-grid / timing —
            // the ground truth for the P28.2 UV / flipbook driver — plus whether
            // it targets the face under the crosshair (`face == -1` = all faces).
            if let Ok(obj) = hit_object.scene.get(current)
                && let Some(tracked) = state.objects().get(&obj.scoped_id)
                && let Ok(tex_anim) = hit_object.tex_anims.get(tracked.geometry)
            {
                let anim = tex_anim.anim;
                let targets_face = picked_face.map(|face| tex_anim.applies_to_face(face.get()));
                warn!(
                    "pick texture-anim {}: mode=0x{:02x} face={} grid={}x{} \
                     start={:.3} length={:.3} rate={:.3} targets_picked_face={:?}",
                    info.full_id(),
                    anim.mode,
                    anim.face,
                    anim.size_x,
                    anim.size_y,
                    anim.start,
                    anim.length,
                    anim.rate,
                    targets_face,
                );
            }
            return;
        }
        let Ok(child_of) = hit_object.parents.get(current) else {
            warn!("pick: hit an entity with no object identity");
            return;
        };
        current = child_of.parent();
    }
}

/// The mesh asset key of a mesh object, or `None` if the object is not a mesh.
fn mesh_key(object: &Object) -> Option<MeshKey> {
    match object.extra.sculpt.map(|sculpt| sculpt.texture) {
        Some(SculptOrMeshKey::Mesh(key)) => Some(key),
        _other => None,
    }
}

/// The sculpt map texture key and topology byte of a sculpted prim, or `None` if
/// the object is not a sculpt (a plain prim, a mesh, or a non-prim).
fn sculpt_key(object: &Object) -> Option<(TextureKey, u8)> {
    let sculpt = object.extra.sculpt?;
    match sculpt.texture {
        SculptOrMeshKey::Sculpt(key) => Some((key, sculpt.sculpt_type)),
        SculptOrMeshKey::Mesh(_) => None,
    }
}

/// Attach (or clear) the object's per-face GLTF render-material references on its
/// geometry-holder entity — the parent of its face entities — so
/// [`register_pbr_materials`](crate::materials::register_pbr_materials) can look a
/// face's PBR material up by index (P27.1). Refreshed on every update, and the
/// component removed when the object carries no PBR material, so a material
/// cleared in-world stops being applied.
fn apply_render_materials(
    geometry: Entity,
    scoped: ScopedObjectId,
    object: &Object,
    commands: &mut Commands,
) {
    let faces: Vec<(u8, Uuid)> = object
        .extra
        .render_material
        .iter()
        .map(|reference| (reference.face, reference.material_id))
        .collect();
    if faces.is_empty() {
        commands.entity(geometry).remove::<ObjectRenderMaterials>();
    } else {
        commands.entity(geometry).insert(ObjectRenderMaterials {
            scoped_id: scoped,
            faces,
        });
    }
}

/// Carry (or clear) the object's decoded texture animation on its geometry-holder
/// entity — the parent of its face entities — so the P28.2 driver can advance it
/// each frame (P28.1). Refreshed on every update: the [`ObjectTextureAnimation`]
/// holder is inserted while the object reports a **running** animation (the
/// [`ON`](sl_client_bevy::texture_anim_mode::ON) bit set) and removed otherwise,
/// so an animation stopped in-world reverts the faces to their static placement.
fn apply_texture_animation(geometry: Entity, object: &Object, commands: &mut Commands) {
    match running_texture_animation(object.texture_animation) {
        Some(anim) => {
            debug!(
                "object {} texture animation: mode=0x{:02x} face={} grid={}x{}",
                object.scoped_id(),
                anim.mode,
                anim.face,
                anim.size_x,
                anim.size_y,
            );
            commands
                .entity(geometry)
                .insert(ObjectTextureAnimation { anim });
        }
        None => {
            commands.entity(geometry).remove::<ObjectTextureAnimation>();
        }
    }
}

/// The result of [`build_object_geometry`]: the spawned face entities, the
/// outstanding build work the object is left owing ([`ObjectBuilds`] — a deferred
/// asset fetch plus whichever category's LOD-rebuild inputs apply), and a flexi
/// prim's seeded [`FlexiChain`].
///
/// The rebuild inputs are category-exclusive: at most one of `prim_rebuild`,
/// `tree_rebuild`, `sculpt_rebuild`, `mesh_rebuild` and `flexi_chain` is ever
/// `Some`, since an object is one category at a time.
#[derive(Debug, Default)]
struct ObjectGeometryBuild {
    /// The child entities spawned for the object's faces / submeshes; empty when
    /// the geometry is still waiting on an asset (or the category renders
    /// nothing).
    face_entities: Vec<Entity>,
    /// The outstanding build work: the deferred asset fetch and the retained
    /// inputs of whichever level-of-detail rebuild the category has.
    ///
    /// `mesh_rebuild` is set here only when a mesh is built immediately from an
    /// already-decoded (warm-cache) asset — the cold-cache path instead sets it in
    /// `apply_object_meshes` when its `PendingGeometry::Mesh` resolves. Without
    /// that a warm-built shared mesh had no `mesh_rebuild` and so never rebuilt its
    /// submeshes when the pixel-area driver swapped the shared geometry's LOD,
    /// leaving it frozen at the coarse level the first instance decoded at.
    builds: ObjectBuilds,
    /// A **flexi** prim's seeded chain (P32.2), which [`simulate_flexi`] drives; a
    /// flexi prim is chain-driven rather than pixel-area LOD managed, so it
    /// carries this in place of `prim_rebuild`.
    flexi_chain: Option<FlexiChain>,
}

/// Build an object's renderable geometry for its category, returning the spawned
/// child entities and — for a mesh or sculpt whose asset has not decoded yet — the
/// pending build to finish once the asset arrives.
///
/// A plain prim is tessellated and spawned immediately. A mesh requests its asset
/// through `mesh_manager` and, if the geometry is already decoded, spawns its
/// submeshes now; otherwise it returns a [`PendingGeometry::Mesh`] so
/// [`apply_object_meshes`] can build it on decode. A sculpt requests its map
/// texture through `manager` (the shared texture store) and, if the map is already
/// decoded, stitches and spawns its face now; otherwise it returns a
/// [`PendingGeometry::Sculpt`] so [`apply_object_sculpts`] can build it on decode.
/// A **tree** generates its branch / leaf geometry immediately from its species
/// (P26.2) and returns a [`PendingTree`] so [`apply_tree_lod`] can regenerate it
/// at a different `TreeTier`. Every other category renders nothing here.
///
/// Alongside the spawned faces the result carries whatever the object still owes:
/// its deferred asset fetch and the retained inputs of its level-of-detail
/// rebuild — a plain prim's re-tessellation inputs ([`PendingPrim`], P21.3), a
/// tree's regeneration inputs ([`PendingTree`], P26.2), a sculpt's re-stitch
/// inputs ([`PendingSculpt`]) — or, for a **flexi** prim, its seeded
/// [`FlexiChain`] (P32.2, in place of `PendingPrim`: a flexi prim is
/// chain-driven, not pixel-area LOD managed).
fn build_object_geometry(
    object: &Object,
    category: ObjectCategory,
    entity: Entity,
    is_hud: bool,
    build: &mut FaceBuild,
) -> ObjectGeometryBuild {
    // A worn attachment's textures / mesh are boosted so they load with the
    // avatar rather than queued behind the surrounding scene (P20.2).
    let priority = worn_base_priority(object);
    match category {
        // A flexi prim (P32.2) builds its geometry from the chain's rest path (at
        // the softness's section count) and is driven by [`simulate_flexi`], so it
        // is NOT on the pixel-area LOD re-tessellation path (no `PendingPrim`); the
        // returned chain seeds its [`FlexiSimState`].
        ObjectCategory::Prim if object.extra.flexible.is_some() => {
            let (faces, chain) = build_flexi_faces(object, entity, priority, build);
            ObjectGeometryBuild {
                face_entities: faces,
                flexi_chain: Some(chain),
                ..ObjectGeometryBuild::default()
            }
        }
        ObjectCategory::Prim => ObjectGeometryBuild {
            face_entities: build_prim_faces(
                object,
                entity,
                priority,
                INITIAL_MANAGED_PRIM_LOD,
                build,
            ),
            builds: ObjectBuilds {
                // Retain the re-tessellation inputs so the pixel-area LOD driver
                // can rebuild this prim at a different level as its on-screen
                // size changes (P21.3).
                prim_rebuild: Some(PendingPrim {
                    shape: object.shape,
                    texture_entry: object.texture_entry.clone(),
                    scale: [object.scale.x, object.scale.y, object.scale.z],
                    priority,
                    intern: build.intern.clone(),
                }),
                ..ObjectBuilds::default()
            },
            ..ObjectGeometryBuild::default()
        },
        ObjectCategory::Mesh => {
            let Some(key) = mesh_key(object) else {
                return ObjectGeometryBuild::default();
            };
            build.mesh_manager.request(key, priority);
            // The store hands back an `Arc`; clone it out so the immutable borrow
            // of `mesh_manager` ends before the submesh build borrows the other
            // resources.
            match build.mesh_manager.decoded(key).map(Arc::clone) {
                // A rigged mesh (one carrying a skin block) is worn by an avatar and
                // must be skinned to its skeleton, never built as a static child —
                // even when its asset is already warm in the cache, which is the
                // case on a runtime re-attach (detach then "add to current outfit").
                // The cold-cache decode path routes rigged meshes to
                // `apply_rigged_attachments` via a `RiggedMesh` pending; the warm
                // cache used to skip that and build static submeshes here, so a
                // re-attached rigged garment rendered unrigged and mislocated. Mirror
                // the decode path: defer to the rigged build (and upgrade to the
                // finest block, since a skinned mesh cannot be pixel-area LOD ranked)
                // unless it is worn on a HUD, which has no skeleton to skin to.
                Some(_decoded) if !is_hud && build.mesh_manager.skin(key).is_some() => {
                    build.mesh_manager.upgrade_to_finest(key);
                    ObjectGeometryBuild {
                        builds: ObjectBuilds {
                            pending: Some(PendingGeometry::RiggedMesh(PendingRiggedMesh {
                                mesh: PendingMesh {
                                    key,
                                    texture_entry: object.texture_entry.clone(),
                                    scale: [object.scale.x, object.scale.y, object.scale.z],
                                    priority,
                                    intern: build.intern.clone(),
                                    in_world_rig: false,
                                },
                            })),
                            ..ObjectBuilds::default()
                        },
                        ..ObjectGeometryBuild::default()
                    }
                }
                Some(decoded) => ObjectGeometryBuild {
                    face_entities: build_mesh_submeshes(
                        &decoded,
                        key,
                        &object.texture_entry,
                        [object.scale.x, object.scale.y, object.scale.z],
                        entity,
                        priority,
                        build,
                    ),
                    builds: ObjectBuilds {
                        // Warm cache: the submeshes were built immediately above,
                        // so (unlike the cold path) no `PendingGeometry::Mesh` will
                        // later set the rebuild inputs. Carry them out here so the
                        // pixel-area LOD driver can rebuild this instance when the
                        // shared geometry's level of detail changes on approach
                        // (the stuck-low-LOD fix).
                        mesh_rebuild: Some(PendingMesh {
                            key,
                            texture_entry: object.texture_entry.clone(),
                            scale: [object.scale.x, object.scale.y, object.scale.z],
                            priority,
                            intern: build.intern.clone(),
                            in_world_rig: false,
                        }),
                        ..ObjectBuilds::default()
                    },
                    ..ObjectGeometryBuild::default()
                },
                None => ObjectGeometryBuild {
                    builds: ObjectBuilds {
                        pending: Some(PendingGeometry::Mesh(PendingMesh {
                            key,
                            texture_entry: object.texture_entry.clone(),
                            scale: [object.scale.x, object.scale.y, object.scale.z],
                            priority,
                            intern: build.intern.clone(),
                            in_world_rig: false,
                        })),
                        ..ObjectBuilds::default()
                    },
                    ..ObjectGeometryBuild::default()
                },
            }
        }
        ObjectCategory::Sculpt => {
            let Some((map, sculpt_type)) = sculpt_key(object) else {
                return ObjectGeometryBuild::default();
            };
            build.faces.manager.request_boosted(map, priority);
            let rebuild = PendingSculpt {
                map,
                sculpt_type,
                shape: object.shape,
                texture_entry: object.texture_entry.clone(),
                scale: [object.scale.x, object.scale.y, object.scale.z],
                priority,
                intern: build.intern.clone(),
            };
            // The store hands back an `Arc`; clone it out so the immutable borrow
            // of `manager` ends before the face build borrows it mutably.
            match build.faces.store.get(map).map(Arc::clone) {
                Some(map_image) => ObjectGeometryBuild {
                    face_entities: build_sculpt_faces(
                        &SculptSource {
                            map: &map_image,
                            map_key: map,
                            sculpt_type,
                            shape: object.shape,
                            texture_entry: &object.texture_entry,
                            scale: [object.scale.x, object.scale.y, object.scale.z],
                        },
                        entity,
                        priority,
                        INITIAL_MANAGED_PRIM_LOD,
                        build,
                    ),
                    builds: ObjectBuilds {
                        // Retain the re-stitch inputs so the pixel-area LOD driver
                        // can rebuild this sculpt at a different level as its
                        // on-screen size changes, exactly as a plain prim's.
                        sculpt_rebuild: Some(rebuild),
                        ..ObjectBuilds::default()
                    },
                    ..ObjectGeometryBuild::default()
                },
                // The map has not decoded yet; `apply_object_sculpts` builds the
                // face — and sets the rebuild inputs — when it does.
                None => ObjectGeometryBuild {
                    builds: ObjectBuilds {
                        pending: Some(PendingGeometry::Sculpt(rebuild)),
                        ..ObjectBuilds::default()
                    },
                    ..ObjectGeometryBuild::default()
                },
            }
        }
        ObjectCategory::Tree => ObjectGeometryBuild {
            face_entities: build_tree_faces(
                tree_species_byte(object),
                INITIAL_TREE_TIER,
                entity,
                priority,
                build,
            ),
            builds: ObjectBuilds {
                // Retain the regeneration inputs so the pixel-area LOD driver can
                // rebuild this tree at a different tier as its size changes (P26.2).
                tree_rebuild: Some(PendingTree {
                    species: tree_species_byte(object),
                    priority,
                }),
                ..ObjectBuilds::default()
            },
            ..ObjectGeometryBuild::default()
        },
        // A grass clump is generated immediately from its species and scale (like
        // a tree) and never needs a deferred asset build or an LOD rebuild; a
        // scale change rebuilds it through the shape fingerprint
        // ([`ShapeFingerprint::grass_spread`]).
        ObjectCategory::Grass => ObjectGeometryBuild {
            face_entities: build_grass_faces(
                object.state,
                [object.scale.x, object.scale.y],
                entity,
                priority,
                build,
            ),
            ..ObjectGeometryBuild::default()
        },
        ObjectCategory::Avatar | ObjectCategory::Other => ObjectGeometryBuild::default(),
    }
}

/// Tessellate a plain prim at level of detail `lod` and spawn one child
/// entity per non-empty [`PrimFace`](sl_client_bevy::PrimFace) under `parent`,
/// each carrying its geometry mesh, its per-face diffuse material (from the
/// object's decoded [`TextureEntry`](sl_client_bevy::TextureEntry)), and a
/// [`PrimFaceEntity`] tag naming its Linden face index. Returns the spawned face
/// entities so a later shape change or LOD swap can rebuild them (offering each
/// face's entity back to its replacement — see [`FaceReuse`]).
///
/// `lod` is the pixel-area-selected tessellation level (P21.3): a new prim starts
/// at [`INITIAL_MANAGED_PRIM_LOD`] and [`apply_prim_lod`] re-tessellates it toward
/// the level its on-screen size warrants.
///
/// Each face's material is built from its `TextureEntry` slot (tint + texture
/// id) by `face_material`, which requests the texture through `manager` and
/// parks the material in `prim_textures` until it decodes (Phase 6). A face whose
/// slot is missing (an object with no texture entry) falls back to an untextured
/// white material.
///
/// The face geometry stays in the prim's local Second Life space; the object
/// entity's `Transform` carries the object's scale / rotation / position and the
/// single Second Life → Bevy basis change for the whole prim.
///
/// The geometry is shared across identical instances through the
/// [`GeometryCache`] keyed by `(shape, lod)` — tessellation only runs when no
/// live instance already holds the same geometry.
fn build_prim_faces(
    object: &Object,
    parent: Entity,
    priority: Priority,
    lod: PrimLod,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    let shape = object.shape;
    spawn_cached_prim_faces(
        GeometryKey::Prim { shape, lod },
        || tessellate(&PrimShapeFloat::from_params(&shape), lod),
        &object.texture_entry,
        [object.scale.x, object.scale.y, object.scale.z],
        parent,
        priority,
        build,
    )
}

/// The Second Life default flexible-object parameters (Firestorm's
/// `FLEXIBLE_OBJECT_DEFAULT_*`), used only as an unreachable fallback when
/// [`build_flexi_faces`] is somehow called on a prim without a flexible block (the
/// caller gates on its presence).
const DEFAULT_FLEXI: FlexiAttributes = FlexiAttributes {
    softness: 2,
    tension: 1.0,
    air_friction: 0.0,
    gravity: 0.3,
    wind_sensitivity: 0.0,
    user_force: [0.0, 0.0, 0.0],
};

/// Tessellate a **flexi** prim at its chain's rest pose and spawn its face
/// entities under `parent` (the geometry holder), returning them alongside the
/// seeded [`FlexiChain`] (P32.2).
///
/// A flexi prim's geometry is the prim's profile swept along the deformed chain
/// path, at a section count of `1 << softness` (fixed, not pixel-area managed). The
/// chain is initialised from the prim's current pose and the rest path built from
/// it, so the spawn geometry is a straight rest chain;
/// [`simulate_flexi`](sl_viewer_kit::flexi::simulate_flexi) then
/// deforms and rewrites these same meshes each frame.
///
/// The faces stay **ordinary `Aabb`-managed entities** — deliberately *not* the
/// skinned-mesh `NoFrustumCulling` opt-out (`viewer-flexi-prim-picking`). The
/// per-frame rewrite goes through `Assets::get_mut`, which marks the mesh asset
/// changed, and Bevy's `calculate_bounds` refreshes a changed mesh's `Aabb` in
/// the same frame (its `AssetChanged<Mesh3d>` branch) — so frustum culling
/// tracks the *bent* geometry rather than the spawn pose. Unlike a skinned mesh
/// (whose deformation happens on the GPU and never exists in the mesh data), a
/// flexi's deformed vertices genuinely live in the asset, so the refreshed
/// bounds are exact. Keeping the `Aabb` is also what makes a flexi **pickable**:
/// `MeshRayCast` reads it non-optionally, so the old opt-out silently excluded
/// flexi prims from left-click touch and the object context menu entirely.
fn build_flexi_faces(
    object: &Object,
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> (Vec<Entity>, FlexiChain) {
    let shape = PrimShapeFloat::from_params(&object.shape);
    let attributes = object
        .extra
        .flexible
        .as_ref()
        .map_or(DEFAULT_FLEXI, flexi_attributes);
    let scale = [object.scale.x, object.scale.y, object.scale.z];
    // The prim's pose seeds the chain: for a root this is its world pose, for a
    // child its parent-local pose (the first simulate step re-anchors it from the
    // live world transform, so a child briefly catches up — see `simulate_flexi`).
    let base_position = [
        object.motion.position.x,
        object.motion.position.y,
        object.motion.position.z,
    ];
    let base_rotation = [
        object.motion.rotation.x,
        object.motion.rotation.y,
        object.motion.rotation.z,
        object.motion.rotation.s,
    ];
    let chain = FlexiChain::new(&shape, &attributes, scale, base_position, base_rotation);
    let path = chain.path(base_position, base_rotation, scale);
    let prim = tessellate_with_path(&shape, FLEXI_LOD, &path);
    // A flexi prim's per-frame deformation rewrites its *meshes*, not its
    // materials, so its faces intern like any other prim's.
    let face_entities =
        spawn_prim_faces(&prim, &object.texture_entry, scale, parent, priority, build);
    (face_entities, chain)
}

/// Seed or clear a flexi prim's [`FlexiSimState`] (P32.2) on the object entity: a
/// prim that built a chain (`Some`) gets the state so
/// [`simulate_flexi`](sl_viewer_kit::flexi::simulate_flexi) drives it;
/// one that did not (a rigid prim, or a prim toggled rigid) has any stale state
/// removed. Mirrors the [`apply_flexi`] block-component reconcile, but for the
/// solver state that rides the built geometry.
fn apply_flexi_sim(
    entity: Entity,
    chain: Option<FlexiChain>,
    object: &Object,
    face_entities: &[Entity],
    commands: &mut Commands,
) {
    match chain {
        Some(chain) => {
            let softness = object
                .extra
                .flexible
                .as_ref()
                .map_or(0, |data| data.softness);
            commands.entity(entity).insert(FlexiSimState {
                chain,
                shape: PrimShapeFloat::from_params(&object.shape),
                softness,
                face_entities: face_entities.to_vec(),
                // Unlatched: the first frames drive the fresh chain onto its rest pose
                // before it latches settled and stops re-uploading.
                rest: None,
            });
        }
        None => {
            commands.entity(entity).remove::<FlexiSimState>();
        }
    }
}

/// Stitch a sculpted prim's decoded sculpt map into geometry and spawn its face
/// entities under `parent`, textured via the Phase 6 pipeline exactly as a plain
/// prim's faces are.
///
/// The map pixels come from the shared [`TextureManager`] (the same fetch /
/// off-thread-decode / disk-cache the Phase 6 texturing drives — the sculpt is
/// not decoded on the render thread), and are laid by [`tessellate_sculpt`] over
/// the prim's own path and profile (`shape`), honouring the object's
/// `sculpt_type` (plane / cylinder / sphere / torus + invert / mirror flags). On
/// the usual circle-on-circle sculpt shape that is one face; on another shape it
/// is that shape's faces, as in the reference. Each face is textured from its
/// `TextureEntry` slot and spawned as a child entity, kept in the prim's local
/// Second Life space — the object entity's `Transform` carries its scale /
/// rotation / position and the single basis change, like a plain prim.
///
/// `lod` is the pixel-area-selected tessellation level: a sculpt is grid-resampled
/// at [`sl_client_bevy::mesh_resolution`] of its map size and that level, so a
/// small or distant one costs a fraction of the triangles a near one does. A new
/// sculpt starts at [`INITIAL_MANAGED_PRIM_LOD`] and [`apply_prim_lod`] re-stitches
/// it toward the level its on-screen size warrants, exactly as for a plain prim.
///
/// The geometry is shared across identical instances through the
/// [`GeometryCache`] keyed by the shape, the map asset (`map_key`), sculpt type,
/// the decoded map's pixel size, and the level — copies of one sculpt stitch the map once, and
/// a re-decode at another discard level (or a LOD swap) is a clean different key.
fn build_sculpt_faces(
    sculpt: &SculptSource,
    parent: Entity,
    priority: Priority,
    lod: PrimLod,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    let &SculptSource {
        map,
        map_key,
        sculpt_type,
        shape,
        texture_entry,
        scale,
    } = sculpt;
    spawn_cached_prim_faces(
        GeometryKey::Sculpt {
            shape,
            map: map_key,
            sculpt_type,
            width: map.width,
            height: map.height,
            lod,
        },
        || tessellate_sculpt(map, sculpt_type, &PrimShapeFloat::from_params(&shape), lod),
        texture_entry,
        scale,
        parent,
        priority,
        build,
    )
}

/// The `LLVOTree` species byte of a tree object: the first byte of its `Data`
/// (genome) field, matching the reference viewer's `mSpecies = ((U8 *)mData)[0]`
/// (`LLVOTree::processUpdateMessage`).
///
/// The `state` byte is **not** the tree species — for a prim it is the
/// attachment-point slot, and Second Life leaves it zero for a tree, carrying the
/// species only in `Data` (a full update's one-byte `Data` field; a compressed
/// update's inline genome byte under the tree flag). Reading `state` rendered
/// every SL tree as species `0` ("Pine 1", a large evergreen) regardless of its
/// real species — big evergreens where the region had autumn trees and ferns.
///
/// The reference never consults `State` for a tree: `mSpecies` is set only from
/// `mData[0]`, and a missing `Data` leaves the prior species (`0` initially).
/// Both grids always send `Data` for a tree (SL only there; OpenSim redundantly
/// in `State` too), so an absent `Data` is degenerate — we default to species `0`
/// like the reference rather than fall back to `state`, which would just
/// reintroduce this bug. Grass differs — the reference reads *its* species from
/// `State` (`getAttachmentState`), so [`build_grass_faces`] keeps using
/// `object.state`.
fn tree_species_byte(object: &Object) -> u8 {
    object.data.first().copied().unwrap_or(0)
}

/// The diffuse texture of a Linden tree or grass object, which comes from its
/// species table rather than a `TextureEntry`. `None` for any other object. An
/// unknown species resolves to species 0, as when it is drawn.
#[must_use]
pub fn plant_texture(object: &Object) -> Option<Uuid> {
    match object.pcode {
        pcode::TREE | pcode::NEW_TREE => tree_species(tree_species_byte(object))
            .or_else(|| tree_species(0))
            .map(|tree| tree.texture_id.uuid()),
        // Grass keeps its species in `State`, unlike a tree.
        pcode::GRASS => grass_species(object.state)
            .or_else(|| grass_species(0))
            .map(|grass| grass.texture_id.uuid()),
        _other => None,
    }
}

/// Generate a Linden tree's branch / leaf geometry for `species_byte` at
/// `TreeTier` `tier` and spawn its single face entity under `parent`, textured
/// with the species diffuse through the Phase 6 pipeline (P26.2).
///
/// The species byte comes from [`tree_species_byte`] (the object's `Data` genome,
/// not `state`); an out-of-range value clamps to species `0`, matching the
/// reference viewer. The geometry (a branch/leaf mesh
/// at the tier's trunk level of detail, or the crossed-quad billboard imposter)
/// is generated by `sl_tree` in unit-outer-scale Second Life space and sized by
/// the tree's [`holder_transform`]. Its diffuse texture is the species'
/// `texture_id` (its trunk region textures the cylinders, its leaf-card region the
/// leaves), fetched and applied exactly as a prim face's — a synthetic white
/// [`TextureFace`] carrying the species texture drives `face_material`, so a
/// tree's leaf alpha upgrades it to blending on decode like any other face.
fn build_tree_faces(
    species_byte: u8,
    tier: TreeTier,
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    // Clamp an unknown species to 0, as the reference viewer does (species 0 is
    // always defined, so the fallback resolves).
    let Some(species) = tree_species(species_byte).or_else(|| tree_species(0)) else {
        return Vec::new();
    };
    let tree = match tier {
        TreeTier::Lod(lod) => tree_geometry(species, lod),
        TreeTier::Billboard => tree_billboard_geometry(species),
    };
    let mesh = build.meshes.add(to_bevy_tree_mesh(&tree));
    // The tree's single diffuse comes from the species table, not a `TextureEntry`.
    let texture_face = TextureFace::new(species.texture_id);
    let material = face_material(
        &texture_face,
        &mut build.faces,
        priority,
        TextureAlpha::Mask,
    );
    // Foliage is alpha-**masked** (cutout), not opaque or blended: the reference
    // viewer renders trees in the alpha-mask pool so the leaf-card texture's alpha
    // clips each leaf to its shape (transparent around the edges) rather than
    // showing a solid quad. A fixed cutoff clips the trunk (opaque) cleanly too.
    // Set here so it is not overridden by the tint-based opaque/blend default.
    if let Some(mut tree_material) = build.faces.materials.get_mut(&material) {
        tree_material.base.alpha_mode = AlphaMode::Mask(TREE_ALPHA_CUTOFF);
    }
    let face_id = PrimFaceId::new(0);
    let mut face = face_commands(face_id, &mut build.reuse, build.commands);
    face.try_insert((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        PrimFaceEntity { face_id },
        FaceTextureDebug(texture_face),
        ChildOf(parent),
    ));
    vec![face.id()]
}

/// Generate a grass clump's crossed-quad blade geometry for the species in
/// `species_byte`, spread over the object's X/Y `scale`, and spawn its single face
/// entity under `parent`, textured with the species diffuse through the Phase 6
/// pipeline (P26.3) — the grass counterpart of [`build_tree_faces`].
///
/// The species byte is the object's `state`; an out-of-range value clamps to
/// species `0`, matching the reference viewer's substitution. The geometry (a fan
/// of up to [`GRASS_MAX_BLADES`] leaning blade cards) is generated by `sl_tree` in
/// absolute-metre Second Life space with the object scale folded into the blade
/// spread, so it is placed by an identity [`holder_transform`] (no further scale).
/// Its diffuse texture is the species' `texture_id`, fetched and applied exactly as
/// a prim face's — a synthetic white [`TextureFace`] drives `face_material`.
///
/// Grass renders in the reference viewer's **alpha-blend** pool (`PASS_GRASS` /
/// `POOL_ALPHA`), so the material is forced to [`AlphaMode::Blend`] here (rather
/// than the cutout mask used for trees) to reproduce the soft-edged blades.
fn build_grass_faces(
    species_byte: u8,
    scale: [f32; 2],
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    // Clamp an unknown species to 0, as the reference viewer does (species 0 is
    // always defined, so the fallback resolves).
    let Some(species) = grass_species(species_byte).or_else(|| grass_species(0)) else {
        return Vec::new();
    };
    let clump = grass_geometry(species, scale[0], scale[1], GRASS_MAX_BLADES);
    let mesh = build.meshes.add(to_bevy_grass_mesh(&clump));
    // The clump's single diffuse comes from the species table, not a `TextureEntry`.
    let texture_face = TextureFace::new(species.texture_id);
    let material = face_material(
        &texture_face,
        &mut build.faces,
        priority,
        TextureAlpha::Mask,
    );
    // Grass is alpha-**blended** (the reference's `PASS_GRASS` / `POOL_ALPHA`), so
    // the soft blade-card edges fade rather than clip. Set here so it is not
    // overridden by the tint-based opaque default.
    if let Some(mut grass_material) = build.faces.materials.get_mut(&material) {
        grass_material.base.alpha_mode = AlphaMode::Blend;
    }
    let face_id = PrimFaceId::new(0);
    let mut face = face_commands(face_id, &mut build.reuse, build.commands);
    face.try_insert((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        PrimFaceEntity { face_id },
        FaceTextureDebug(texture_face),
        ChildOf(parent),
    ));
    vec![face.id()]
}

/// Overwrite a face `mesh`'s UV0 with planar-texgen coordinates when its
/// `texture_face` requests planar mapping (`TEX_GEN_PLANAR`).
///
/// A planar face ignores the volume's stored UVs; the reference viewer projects
/// each vertex's texture coordinate from its position (in the object's local
/// Second Life space, scaled by the object size) and normal via
/// [`planar_texgen_uv`]. The projected coordinate gets the same `1 − v` flip
/// [`to_bevy_prim_mesh`] / [`to_bevy_mesh`] apply to stored UVs, so a planar face
/// samples the texture the same way up; the per-face repeats / offset / rotation
/// still apply afterwards through the material's `uv_transform`, matching the
/// reference viewer's order (`planarProjection` then `xform`). A no-op for a
/// non-planar face, or when the face carries no per-vertex normals to project
/// from.
fn apply_planar_texgen(
    mesh: &mut Mesh,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    texture_face: &TextureFace,
    scale: [f32; 3],
) {
    if !texture_face.is_planar_texgen() || normals.len() != positions.len() {
        return;
    }
    let uvs: Vec<[f32; 2]> = positions
        .iter()
        .zip(normals.iter())
        .map(|(&position, &normal)| {
            let [u, v] = planar_texgen_uv(position, normal, scale);
            [u, 1.0 - v]
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
}

/// Spawn one child entity per non-empty [`PrimFace`](sl_client_bevy::PrimFace) of
/// a tessellated [`PrimMesh`] under `parent`, each carrying its geometry mesh, its
/// per-face diffuse material (from `texture_entry`), and a [`PrimFaceEntity`] tag.
/// Returns the face entities so a later shape change can rebuild them. Shared by the plain-prim ([`build_prim_faces`]) and sculpt
/// ([`build_sculpt_faces`]) paths, which differ only in how the `PrimMesh` was
/// produced.
///
/// Each face's material is built from its `TextureEntry` slot (tint + texture id)
/// by `face_material`, which requests the texture through `manager` and parks
/// the material in `prim_textures` until it decodes (Phase 6). A face whose slot is
/// missing (an object with no texture entry) falls back to an untextured white
/// material. The face geometry stays in the object's local Second Life space.
fn spawn_prim_faces(
    prim: &PrimMesh,
    texture_entry: &[u8],
    scale: [f32; 3],
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    let entry = decode_texture_entry(texture_entry, prim.faces.len());
    // The slot every face falls back to when the object carries no texture entry:
    // an untextured, opaque-white (untinted) face.
    let default_face = TextureFace::new(TextureKey::from(Uuid::nil()));
    let mut face_entities = Vec::new();
    for face in &prim.faces {
        if face.is_empty() {
            continue;
        }
        let texture_face = entry.face(face.face_id.as_usize()).unwrap_or(&default_face);
        let mut bevy_mesh = to_bevy_prim_mesh(face);
        apply_planar_texgen(
            &mut bevy_mesh,
            &face.positions,
            &face.normals,
            texture_face,
            scale,
        );
        let mesh = build.meshes.add(bevy_mesh);
        let entity = spawn_face_entity(mesh, texture_face, face.face_id, parent, priority, build);
        face_entities.push(entity);
    }
    face_entities
}

/// Read-only access to which Linden face every live face entity draws — what a
/// rebuild reads to hand each replacement face the entity that drew it (see
/// `FaceReuse`). Every system that can re-tessellate an object takes one.
pub type FaceIds<'w, 's> = Query<'w, 's, &'static PrimFaceEntity>;

// ---------------------------------------------------------------------------
// The stores a geometry build writes through, bundled.
// ---------------------------------------------------------------------------

/// The stores one geometry build spawns and writes through, taken straight from
/// the world by the five systems that build object geometry.
///
/// Twelve builders in this module used to thread these nine by hand, which is
/// what made every one of them a fourteen-parameter signature. They travel as
/// one [`FaceBuild`] instead (`GeometryStores::build`).
#[expect(
    missing_debug_implementations,
    reason = "the asset stores here are Bevy `Assets<T>` collections, none of which implements \
              Debug; a hand-written impl could only print the field names"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct GeometryStores<'w, 's> {
    /// What spawns and despawns the object / face entities.
    commands: Commands<'w, 's>,
    /// The mesh store a tessellation is uploaded into.
    meshes: ResMut<'w, Assets<Mesh>>,
    /// The face materials written.
    materials: ResMut<'w, Assets<FaceMaterial>>,
    /// The fetch / priority side of the texture pipeline.
    manager: ResMut<'w, TextureManager>,
    /// The decoded textures a face's alpha is read from.
    store: Res<'w, DecodedTextures>,
    /// The per-prim texture bookkeeping.
    prim_textures: ResMut<'w, PrimTextures>,
    /// The decoded-mesh store a rigged / mesh object builds from.
    mesh_manager: ResMut<'w, MeshManager>,
    /// The cross-object tessellation cache.
    cache: ResMut<'w, GeometryCache>,
    /// The cross-object interned-material cache.
    material_cache: ResMut<'w, MaterialCache>,
    /// What RLV changes about what is drawn — the `@setcam_textures` texture
    /// a face of an unworn object is drawn with. Absent without the RLV layer.
    overrides: Option<Res<'w, RlvRenderOverrides>>,
}

impl<'w, 's> GeometryStores<'w, 's> {
    /// The per-object build context the builder chain takes: the stores borrowed
    /// together, an empty reuse pool and the neutral intern decision. Each object
    /// the run builds re-seeds [`FaceBuild::reuse`] and [`FaceBuild::intern`].
    fn build(&mut self) -> FaceBuild<'_, 'w, 's> {
        FaceBuild {
            commands: &mut self.commands,
            meshes: &mut self.meshes,
            faces: FaceStores {
                materials: &mut self.materials,
                manager: &mut self.manager,
                store: &self.store,
                prim_textures: &mut self.prim_textures,
            },
            mesh_manager: &mut self.mesh_manager,
            cache: &mut self.cache,
            material_cache: &mut self.material_cache,
            reuse: FaceReuse::none(),
            intern: MaterialInternContext::default(),
            forced_texture: self
                .overrides
                .as_deref()
                .and_then(|overrides| overrides.forced_texture),
        }
    }
}

/// Everything one object's face build reads, writes and spawns through.
///
/// The stores are borrowed once per system run (`GeometryStores::build`); the
/// last two are per-object and re-seeded for each object a run builds.
#[expect(
    missing_debug_implementations,
    reason = "the asset stores here are Bevy `Assets<T>` collections, none of which implements \
              Debug; a hand-written impl could only print the field names"
)]
pub struct FaceBuild<'a, 'w, 's> {
    /// What spawns and despawns the face entities.
    commands: &'a mut Commands<'w, 's>,
    /// The mesh store a tessellation is uploaded into.
    meshes: &'a mut Assets<Mesh>,
    /// The four stores a face's material is composed through.
    faces: FaceStores<'a>,
    /// The decoded-mesh store.
    mesh_manager: &'a mut MeshManager,
    /// The cross-object tessellation cache.
    cache: &'a mut GeometryCache,
    /// The cross-object interned-material cache.
    material_cache: &'a mut MaterialCache,
    /// The faces this object had, offered to the faces it is about to have.
    reuse: FaceReuse,
    /// The object-level inputs of the per-face material-intern decision.
    intern: MaterialInternContext,
    /// The texture `@setcam_textures` draws every face of an unworn object
    /// with, for this whole run (`intern` says whether this object is worn).
    forced_texture: Option<TextureKey>,
}

/// The sculpt map and shape one [`build_sculpt_faces`] call tessellates: the
/// decoded map and its key, the sculpt type, and the prim shape / texture entry
/// / scale the resulting geometry is textured and sized by.
#[derive(Clone, Copy)]
struct SculptSource<'a> {
    /// The decoded sculpt map.
    map: &'a DecodedTexture,
    /// Its texture key, part of the geometry cache key.
    map_key: TextureKey,
    /// The sculpt stitching type.
    sculpt_type: u8,
    /// The prim shape parameters the sculpt is cut by.
    shape: PrimShapeParams,
    /// The object's `TextureEntry`, which textures the resulting faces.
    texture_entry: &'a [u8],
    /// The object's Second Life scale.
    scale: [f32; 3],
}

/// The face entities an object already has, offered to its own rebuild so each
/// replacement face **updates the entity that drew it** rather than despawning it
/// and spawning a fresh one.
///
/// A rebuild — a re-tessellation after a shape or texture change, a level-of-detail
/// swap, a mesh or sculpt map arriving — used to `despawn_prim_faces` and then
/// build. That left the object with brand-new face entities carrying none of the
/// per-face state other systems had attached, most visibly the pick tag: a face
/// spawned this frame is only tagged by `assign_object_face_pick_tags` on a later
/// one, so every click that landed on a re-meshing prim resolved to nothing at all
/// and was silently dropped ([[viewer-prim-rebuild-drops-a-click]]). It also raced
/// every system holding a face entity id ([[viewer-object-face-entity-respawn-churn]]).
///
/// Keyed by **Linden face id**, not by position in the build order: a face entity's
/// identity downstream *is* its face — its pick-registry slot records
/// `(object, face)` — so handing face 3's entity to face 4 would answer clicks with
/// the wrong face. A face the rebuild does not produce again is left in the pool
/// and despawned by [`FaceReuse::despawn_unused`]; a face the pool does not hold is
/// spawned as before.
///
/// [`FaceReuse::none`] is the empty pool a first build takes: with nothing to hand
/// back, every face spawns.
#[derive(Debug, Default)]
struct FaceReuse {
    /// The still-live face entities on offer, by the face each one draws. Emptied
    /// as the rebuild claims them.
    by_face: HashMap<PrimFaceId, Entity>,
}

impl FaceReuse {
    /// The empty pool: a first build of an object that has no faces yet.
    fn none() -> Self {
        Self::default()
    }

    /// The pool an object's existing `face_entities` make up, `faces` naming the
    /// face each one draws. An entity `faces` does not answer for — one already
    /// despawned, or spawned this same frame and so not yet in the query's view —
    /// is simply not offered, and its replacement spawns as it always did.
    fn of(face_entities: &[Entity], faces: &FaceIds) -> Self {
        let mut by_face = HashMap::new();
        for &entity in face_entities {
            if let Ok(face) = faces.get(entity) {
                let _replaced = by_face.insert(face.face_id, entity);
            }
        }
        Self { by_face }
    }

    /// Claim the entity that last drew `face_id`, if the pool holds one.
    fn take(&mut self, face_id: PrimFaceId) -> Option<Entity> {
        self.by_face.remove(&face_id)
    }

    /// Despawn whatever the rebuild did not claim — the faces this geometry no
    /// longer has (a shape change that dropped a cut face, a category change).
    fn despawn_unused(self, commands: &mut Commands) {
        for entity in self.by_face.into_values() {
            commands.entity(entity).try_despawn();
        }
    }
}

/// The [`EntityCommands`] a face build writes itself through: the entity that
/// last drew `face_id` when `reuse` still offers one, a fresh entity otherwise.
///
/// A pooled entity is one the world held when the rebuild's system ran; a despawn
/// queued since (an object removed by an earlier event in the same frame) has not
/// applied yet, so the caller's writes stay `try_` — tolerant of the entity dying
/// between the queue and the flush.
fn face_commands<'a>(
    face_id: PrimFaceId,
    reuse: &mut FaceReuse,
    commands: &'a mut Commands,
) -> EntityCommands<'a> {
    let reused = reuse
        .take(face_id)
        .filter(|&entity| commands.get_entity(entity).is_ok());
    match reused {
        // The same entity, re-described: its pick tag, its registry slot and every
        // other component a system attached to *this face* survive the rebuild.
        Some(entity) => commands.entity(entity),
        None => commands.spawn_empty(),
    }
}

/// Whether this face is **fully transparent** and so must not be rendered at
/// all — the port of the reference viewer's alpha-pool gate
/// (`LLVOVolume::rebuildGeom`, `llvovolume.cpp`):
///
/// ```text
/// if (alpha > 0.f || te->getGlow() > 0.f)
/// { //only treat as alpha in the pipeline if < 100% transparent
///     drawablep->setState(LLDrawable::HAS_ALPHA);
///     add_face(sAlphaFaces, alpha_count, facep);
/// }
/// ```
///
/// A face at 100% transparency is added to **no** draw batch there: it is not
/// drawn, and — because it is in no batch at all — it does not cast a shadow
/// either. This viewer used to build such a face like any other. Its blend-pass
/// draw contributes nothing (coverage zero), but its Bevy shadow caster does
/// not consult coverage, so a fully transparent prim cast a solid shadow: the
/// invisible root box a linkset is commonly built around (an animesh's control
/// root, a vehicle's hull) darkened everything it enclosed.
///
/// `alpha` is the **tint** alpha, not the texture's: a face made invisible by a
/// transparent *texture* still renders (and still masks / blends its texels).
/// The glow term is why a zero-alpha face is kept when it glows — SL's glow is
/// carried on a face that need not be visible itself.
///
/// The `LLMaterial` diffuse alpha mode cannot rescue such a face here: R25
/// established that a non-opaque tint keeps its blend pass whatever the legacy
/// material says (`legacy_materials::OPAQUE_TINT_ALPHA`), so a zero-alpha tint
/// is decided once, at build, and never flips later.
///
/// This is the **legacy** (Blinn-Phong) half of the gate. A face carrying a glTF
/// render material is decided from that material's base-colour alpha instead —
/// the two are alternatives, not a conjunction, exactly as the reference reads
/// `alpha = is_pbr ? gltf_mat->mBaseColor.mV[3] : te->getColor().mV[3]` — so the
/// PBR pipeline overrides this verdict on the faces it owns
/// ([`materials::pbr_face_is_fully_transparent`](crate::materials::pbr_face_is_fully_transparent)).
pub(crate) fn is_fully_transparent(texture_face: &TextureFace) -> bool {
    texture_face.color[3] == 0 && texture_face.glow <= 0.0
}

/// Build one face child entity under `parent`, carrying `mesh` and the per-face
/// diffuse material built from `texture_face` (via [`intern_face_material`],
/// which requests the texture through `manager` and parks the material in
/// `prim_textures` until it decodes — the Phase 6 pipeline). The shared tail of
/// every face-geometry build path, cached or not — and the interception point
/// of the cross-instance [`MaterialCache`]: a face `intern` judges internable
/// shares one material handle with every identical face (so matched-geometry
/// copies batch into instanced draws) and is marked [`SharedFaceMaterial`] for
/// the copy-on-write detach net; an excluded face keeps a private material.
///
/// Reuses this face's previous entity when `reuse` still holds one (see
/// [`FaceReuse`]), overwriting its geometry, material and face description in
/// place; only a face with no predecessor spawns a new entity.
fn spawn_face_entity(
    mesh: Handle<Mesh>,
    texture_face: &TextureFace,
    face_id: PrimFaceId,
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Entity {
    // `@setcam_textures`: a face of an object nobody wears is drawn with the
    // forced texture. The swap happens before the material is interned, so the
    // texture is part of its key — a face shares only with faces drawn alike.
    let forced = build
        .forced_texture
        .filter(|_| !build.intern.worn())
        .map(ForcedFaceTexture);
    let drawn = drawn_face(texture_face, forced.as_ref());
    let (material, shared) = intern_face_material(
        &drawn,
        build.intern.internable(face_id, texture_face),
        build.material_cache,
        &mut build.faces,
        priority,
    );
    // The per-face half of the texture-edit diagnostics (off unless
    // `TEXTURE_EDIT_LOG_TARGET` is enabled): what each face is actually drawn
    // from, after an edit's echo re-tessellated the object.
    debug!(
        target: TEXTURE_EDIT_LOG_TARGET,
        "built face {}: rgba{:?} tex={} glow={:.2} mat={} shared={shared}",
        face_id.get(),
        texture_face.color,
        texture_face.texture_id.uuid().simple(),
        texture_face.glow,
        texture_face.material_id.is_some_and(|id| !id.is_nil()),
    );
    // The reference's fully-transparent cull: a face whose tint alpha is zero is
    // not drawn at all. Written on every build (not only the first) so a face
    // that a re-texture turns transparent — or back — follows its entry, since
    // `FaceReuse` re-describes the entity it already had.
    //
    // This is the verdict for a face with **no** glTF render material. A PBR
    // face's verdict comes from its base-colour alpha instead, so the material
    // pipeline overwrites both of these the moment it composes the face
    // (`crate::materials::apply_pbr_face_visibility`); until then a freshly-built
    // PBR face wears the legacy verdict, which for the usual opaque tint is the
    // same answer.
    let culled = is_fully_transparent(texture_face);
    let built = (
        Mesh3d(mesh),
        MeshMaterial3d(material),
        PrimFaceEntity { face_id },
        FaceTextureDebug(*texture_face),
        ChildOf(parent),
        if culled {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        },
    );
    let mut face = face_commands(face_id, &mut build.reuse, build.commands);
    face.try_insert(built);
    if let Some(forced) = forced {
        face.try_insert(forced);
    } else {
        face.try_remove::<ForcedFaceTexture>();
    }
    if culled {
        face.try_insert(TransparencyCulled);
    } else {
        face.try_remove::<TransparencyCulled>();
    }
    // Interning is a per-build decision, so a face that shared a material and no
    // longer does must lose the marker as well as the handle.
    if shared {
        face.try_insert(SharedFaceMaterial);
    } else {
        face.try_remove::<SharedFaceMaterial>();
    }
    face.id()
}

/// Try to spawn `key`'s faces purely from the cross-instance [`GeometryCache`]:
/// when **every** non-empty face revives a live shared mesh handle (the planar
/// variant at this instance's quantized scale for a planar-texgen face, the
/// scale-independent one otherwise), spawn the face entities with zero
/// tessellation / conversion work and return them (`Ok`).
///
/// Otherwise return the partial revival (`Err`): the handles that *did* revive,
/// keyed by face id, so the caller's geometry build reuses them and only builds
/// the rest. An unrecorded key yields an empty map.
fn spawn_revived_faces(
    key: &GeometryKey,
    texture_entry: &[u8],
    quantized: ScaleMm,
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Result<Vec<Entity>, HashMap<PrimFaceId, Handle<Mesh>>> {
    let Some(face_count) = build.cache.cached_face_count(key) else {
        return Err(HashMap::new());
    };
    let entry = decode_texture_entry(texture_entry, face_count);
    // The slot every face falls back to when the object carries no texture entry:
    // an untextured, opaque-white (untinted, non-planar) face.
    let default_face = TextureFace::new(TextureKey::from(Uuid::nil()));
    let Some(revived) = build.cache.revive(
        key,
        quantized,
        |face_id| {
            entry
                .face(face_id.as_usize())
                .unwrap_or(&default_face)
                .is_planar_texgen()
        },
        build.meshes,
    ) else {
        return Err(HashMap::new());
    };
    if !revived.complete() {
        return Err(revived
            .faces
            .into_iter()
            .filter_map(|face| face.mesh.map(|mesh| (face.face_id, mesh)))
            .collect());
    }
    build.cache.note_hit();
    let face_entities = revived
        .faces
        .into_iter()
        .filter_map(|face| {
            let mesh = face.mesh?;
            let texture_face = entry.face(face.face_id.as_usize()).unwrap_or(&default_face);
            Some(spawn_face_entity(
                mesh,
                texture_face,
                face.face_id,
                parent,
                priority,
                build,
            ))
        })
        .collect();
    Ok(face_entities)
}

/// Spawn the face entities of a cacheable tessellated geometry (a plain prim or
/// a sculpt), sharing mesh handles across identical instances through the
/// [`GeometryCache`]: a full revival spawns without running
/// `tessellate_geometry` at all; otherwise the geometry is produced once and
/// only the faces without a live shared asset are converted and uploaded (and
/// recorded for the next instance). A planar-texgen face bakes the object
/// scale into its UVs ([`apply_planar_texgen`]), so it shares per quantized
/// scale rather than unconditionally.
fn spawn_cached_prim_faces(
    key: GeometryKey,
    tessellate_geometry: impl FnOnce() -> PrimMesh,
    texture_entry: &[u8],
    scale: [f32; 3],
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    let quantized = scale_mm(scale);
    let mut revived =
        match spawn_revived_faces(&key, texture_entry, quantized, parent, priority, build) {
            Ok(face_entities) => return face_entities,
            Err(partial) => partial,
        };
    let any_revived = !revived.is_empty();
    let prim = tessellate_geometry();
    let entry = decode_texture_entry(texture_entry, prim.faces.len());
    // The slot every face falls back to when the object carries no texture entry:
    // an untextured, opaque-white (untinted) face.
    let default_face = TextureFace::new(TextureKey::from(Uuid::nil()));
    build.cache.ensure_entry(key, prim.faces.len());
    let mut face_entities = Vec::new();
    for face in &prim.faces {
        if face.is_empty() {
            continue;
        }
        let texture_face = entry.face(face.face_id.as_usize()).unwrap_or(&default_face);
        let mesh = match revived.remove(&face.face_id) {
            Some(mesh) => mesh,
            None => {
                let mut bevy_mesh = to_bevy_prim_mesh(face);
                apply_planar_texgen(
                    &mut bevy_mesh,
                    &face.positions,
                    &face.normals,
                    texture_face,
                    scale,
                );
                // Whether planar UVs were actually baked (the same condition
                // `apply_planar_texgen` no-ops on): only then is the mesh a
                // scale-dependent variant.
                let planar =
                    texture_face.is_planar_texgen() && face.normals.len() == face.positions.len();
                let mesh = build.meshes.add(bevy_mesh);
                build
                    .cache
                    .record_face(key, face.face_id, planar.then_some(quantized), mesh.id());
                mesh
            }
        };
        let entity = spawn_face_entity(mesh, texture_face, face.face_id, parent, priority, build);
        face_entities.push(entity);
    }
    if any_revived {
        build.cache.note_partial_hit();
    } else {
        build.cache.note_miss();
    }
    face_entities
}

/// Spawn one child entity per non-empty submesh of a decoded mesh under `parent`,
/// each carrying its geometry mesh, its per-face diffuse material (from the
/// object's decoded [`TextureEntry`](sl_client_bevy::TextureEntry) slot), and a
/// [`PrimFaceEntity`] tag naming the submesh (Linden face) index. Returns the
/// entities so a later shape change can rebuild them.
///
/// Each submesh maps to one Linden face: the material comes from the object's
/// `TextureEntry` slot at the submesh's index (via `face_material`, sharing the
/// Phase 6 texture pipeline), and empty `NoGeometry` submeshes are skipped while
/// still counting as a face slot (so later submeshes keep their correct index).
/// The mesh geometry stays in the object's local Second Life space; the object
/// entity's `Transform` carries the object's scale / rotation / position and the
/// single Second Life → Bevy basis change for the whole object.
///
/// The converted Bevy meshes are shared across identical instances through the
/// [`GeometryCache`] keyed by `(mesh_key, decoded.lod)`: copies of one mesh
/// asset (which already share the *decoded* geometry via `MeshManager`)
/// additionally share one converted, GPU-uploaded mesh per submesh instead of
/// each re-converting and re-uploading their own.
fn build_mesh_submeshes(
    decoded: &DecodedMesh,
    mesh_key: MeshKey,
    texture_entry: &[u8],
    scale: [f32; 3],
    parent: Entity,
    priority: Priority,
    build: &mut FaceBuild,
) -> Vec<Entity> {
    let key = GeometryKey::Mesh {
        mesh: mesh_key,
        lod: decoded.lod,
    };
    let quantized = scale_mm(scale);
    let mut revived =
        match spawn_revived_faces(&key, texture_entry, quantized, parent, priority, build) {
            Ok(face_entities) => return face_entities,
            Err(partial) => partial,
        };
    let any_revived = !revived.is_empty();
    let entry = decode_texture_entry(texture_entry, decoded.submeshes.len());
    // The slot every face falls back to when the object carries no texture entry:
    // an untextured, opaque-white (untinted) face.
    let default_face = TextureFace::new(TextureKey::from(Uuid::nil()));
    build.cache.ensure_entry(key, decoded.submeshes.len());
    let mut face_entities = Vec::new();
    for (index, submesh) in decoded.submeshes.iter().enumerate() {
        // Skip a submesh with no renderable geometry — the explicit `NoGeometry`
        // marker *or* a `no_geometry == false` submesh that still decoded to zero
        // vertices. Converting the latter yields a zero-vertex mesh the GPU mesh
        // allocator floods the log over (viewer-r26) and which renders nothing.
        if !submesh.has_geometry() {
            continue;
        }
        let texture_face = entry.face(index).unwrap_or(&default_face);
        // The submesh index is the Linden face index; a mesh has few faces, so the
        // widening never saturates in practice (a clamp keeps it lint-clean).
        let face_id = PrimFaceId::new(u16::try_from(index).unwrap_or(u16::MAX));
        let mesh = match revived.remove(&face_id) {
            Some(mesh) => mesh,
            None => {
                let mut bevy_mesh = to_bevy_mesh(submesh);
                apply_planar_texgen(
                    &mut bevy_mesh,
                    &submesh.positions,
                    &submesh.normals,
                    texture_face,
                    scale,
                );
                // Whether planar UVs were actually baked (the same condition
                // `apply_planar_texgen` no-ops on): only then is the mesh a
                // scale-dependent variant.
                let planar = texture_face.is_planar_texgen()
                    && submesh.normals.len() == submesh.positions.len();
                let mesh = build.meshes.add(bevy_mesh);
                build
                    .cache
                    .record_face(key, face_id, planar.then_some(quantized), mesh.id());
                mesh
            }
        };
        let entity = spawn_face_entity(mesh, texture_face, face_id, parent, priority, build);
        face_entities.push(entity);
    }
    if any_revived {
        build.cache.note_partial_hit();
    } else {
        build.cache.note_miss();
    }
    face_entities
}

/// Mirror the object's `llSetText` floating text onto its entity as an
/// [`ObjectFloatingText`], which [`crate::hover_text`] renders as a world-space
/// billboard. Removed when the text is cleared (`llSetText("")` — an empty
/// string) or when the object is a HUD attachment (whose floating text renders
/// in HUD screen space, not the world, and is out of scope here). Refreshed on
/// every update; a terse motion update carries the cached text unchanged, so
/// the mirrored value stays put and the change-guarded renderer stays quiet.
fn apply_floating_text(entity: Entity, object: &Object, is_hud: bool, commands: &mut Commands) {
    use crate::hover_text::ObjectFloatingText;
    if is_hud || object.text.is_empty() {
        commands.entity(entity).remove::<ObjectFloatingText>();
    } else {
        commands.entity(entity).insert(ObjectFloatingText {
            object: object.full_id.uuid(),
            text: object.text.clone(),
            raw_color: object.text_color,
        });
    }
}

/// Whether `object` is a server-flagged **physical root prim** the viewer drives
/// kinematically: it carries `FLAGS_USE_PHYSICS`, is a linkset root (its
/// children ride along via the Bevy hierarchy), is not a worn attachment (the
/// reference viewer skips linear interpolation for attachments — they follow
/// their wearer's skeleton joint instead), and is **not an avatar**.
///
/// The avatar guard matters: the simulator can flag avatars (`pcode` 47)
/// `FLAGS_USE_PHYSICS` — they have a (server-simulated) physical presence — so
/// without this check an avatar object would become a kinematic "physical prim"
/// with a cuboid collider at head height, which the third-person camera then
/// collides with, yanking the eye into the avatar's head. Avatars are driven by
/// `drive_avatar_motion` (the `avatars.rs` path), never this prim path, and carry
/// **no** collider by design (so the camera does not pull in for them). Whether an
/// avatar update carries the flag appears to be region / parcel dependent (it
/// surfaced on one test grid and not another), so the guard keys on the `pcode`,
/// not on the flag — the viewer never fabricates a client-side collider for an
/// avatar regardless of what drives the flag (the sim owns avatar bump physics).
const fn is_physical_root(object: &Object) -> bool {
    object.update_flags & FLAGS_USE_PHYSICS != 0
        && object.parent_id.get() == 0
        && object.attachment_point_id().is_none()
        && object.pcode != pcode::AVATAR
}

/// Attach, refresh, or remove the [`PhysicalObject`] marker on an object entity to
/// match its current physical-root status — the physics counterpart of
/// [`apply_light`] / [`apply_particles`], called from
/// [`apply_object`] on every add and update so a prim toggled
/// physical / non-physical (or moved by a terse update) is reflected. The avian
/// [`RigidBody`] / [`Collider`] themselves are managed by
/// `drive_physical_objects` from this marker's presence.
fn apply_physics(entity: Entity, object: &Object, commands: &mut Commands) {
    if is_physical_root(object) {
        refresh_physical_motion(entity, object, commands);
    } else {
        commands.entity(entity).remove::<PhysicalObject>();
    }
}

/// Re-seed a **physical** root prim's authoritative motion snapshot (a fresh
/// [`PhysicalObject`] insert restarts the dead-reckoning from it) without the
/// `apply_physics` remove side — the motion-only fast path in the object
/// update, where the physics flag is known unchanged, calls this so a
/// non-physical mover no longer pays a no-op remove per motion packet. A
/// no-op for a non-physical object.
fn refresh_physical_motion(entity: Entity, object: &Object, commands: &mut Commands) {
    if is_physical_root(object) {
        commands.entity(entity).insert(PhysicalObject {
            full_key: object.full_id,
            position: object.motion.position.clone(),
            velocity: object.motion.velocity.clone(),
            acceleration: object.motion.acceleration.clone(),
            rotation: object.motion.rotation.clone(),
            angular_velocity: object.motion.angular_velocity.clone(),
            region_handle: object.region_handle,
            scale: object.scale.clone(),
        });
    }
}

/// Attach, retune or remove the [`ObjectSpin`] of an object entity to match the
/// angular velocity of its latest update. A physical root has none: its spin is
/// part of its dead-reckoning ([`refresh_physical_motion`]).
///
/// An object already spinning is retuned rather than given a fresh component, so
/// an update that says nothing new about its rotation does not make it jump back
/// to the authored one.
fn apply_spin(entity: Entity, object: &Object, commands: &mut Commands) {
    let spin = if is_physical_root(object) {
        None
    } else {
        ObjectSpin::of(object)
    };
    match spin {
        Some(spin) => {
            let update = spin.clone();
            commands
                .entity(entity)
                .entry::<ObjectSpin>()
                .and_modify(move |mut current| current.retune(&update))
                .or_insert(spin);
        }
        None => {
            commands.entity(entity).remove::<ObjectSpin>();
        }
    }
}

/// Reconcile an object entity's [`ObjectParticleSystem`] component (P30.1) with
/// its current particle-system block: insert / refresh it when the object is a
/// live particle source, remove it when the source was cleared in-world (a null
/// system) or the object stopped carrying one. Called on both the spawn and
/// update paths so a source toggled on or off between updates is tracked, the way
/// [`apply_light`] is for lights.
fn apply_particles(
    entity: Entity,
    particles: Option<ObjectParticleSystem>,
    commands: &mut Commands,
) {
    match particles {
        Some(particles) => {
            let system = &particles.system;
            debug!(
                "object particle source: pattern={:#04x} flags={:#x} burst_rate={:.2}s \
                 burst_count={} part_max_age={:.2}s texture={:?} target={:?}",
                system.pattern,
                system.flags,
                system.burst_rate,
                system.burst_part_count,
                system.part_max_age,
                system.texture_id,
                system.target_id,
            );
            commands.entity(entity).insert(particles);
        }
        None => {
            commands.entity(entity).remove::<ObjectParticleSystem>();
        }
    }
}

/// Reconcile an object entity's `ObjectReflectionProbe` component with its
/// current reflection-probe block: insert / refresh it when the prim is a probe,
/// remove it when the prim was changed to non-probe in-world (the block dropped) or
/// never was one. Called on both the spawn and update paths so a prim toggled probe
/// on or off between updates is tracked, the way [`apply_flexi`](sl_viewer_kit::flexi) /
/// [`apply_light`] / [`apply_particles`] are.
fn apply_reflection_probe(
    entity: Entity,
    probe: Option<ObjectReflectionProbe>,
    commands: &mut Commands,
) {
    match probe {
        Some(probe) => {
            let data = &probe.data;
            debug!(
                "object reflection probe: ambiance={:.2} clip_distance={:.2}m \
                 box_volume={} dynamic={} mirror={}",
                data.ambiance,
                data.clip_distance,
                data.flags.contains(ReflectionProbeFlags::BOX_VOLUME),
                data.flags.contains(ReflectionProbeFlags::DYNAMIC),
                data.flags.contains(ReflectionProbeFlags::MIRROR),
            );
            commands.entity(entity).insert(probe);
        }
        None => {
            commands.entity(entity).remove::<ObjectReflectionProbe>();
        }
    }
}

/// Reconcile an object entity's [`ObjectLight`] component (P25.1) with its current
/// light block: insert / refresh it when the object is a light source, remove it
/// when the light was cleared in-world. Called on both the spawn and update paths
/// so a light toggled on or off between updates is tracked.
fn apply_light(entity: Entity, light: Option<ObjectLight>, commands: &mut Commands) {
    match light {
        Some(light) => {
            debug!(
                "object light: spotlight={} emitted={:?} radius={:.2}m falloff={:.2} \
                 cutoff={:.1}deg",
                light.is_spotlight(),
                light.effective_linear_color(),
                light.radius,
                light.falloff,
                light.cutoff,
            );
            commands.entity(entity).insert(light);
        }
        None => {
            commands.entity(entity).remove::<ObjectLight>();
        }
    }
}

/// Spawn or update the entity for `object`, keeping its transform, classification,
/// and linkset parenting current.
/// Apply one object update — spawn a new object, or move / reshape / retexture a
/// known one. Returns `true` when it **built geometry** (a new spawn, or a known
/// object's shape/texture re-tessellation), which creates the object's face materials
/// and is what [`update_objects`] budgets per frame; `false` for a motion-only move,
/// a component-only refresh, or anything that touched no geometry.
fn apply_object(
    state: &mut ObjectState,
    object: &Object,
    faces: &FaceIds,
    build: &mut FaceBuild,
) -> bool {
    let scoped = object.scoped_id();
    let parent = object.scoped_parent_id();
    let is_root = object.parent_id.get() == 0;
    // A non-zero attachment-point id marks an attachment worn on an avatar: its
    // `parent` is the avatar, and it is parented to that avatar's skeleton joint
    // (P16.1) by `adopt_pending_attachments`, not to a linkset root here.
    let attachment_point = object.attachment_point_id();
    // The inventory item the attachment was worn from, which for a *temporary*
    // attachment is the object's own id (the RLV admission test's one exclusion
    // — `rlv::is_temp_attachment`). `None` on an update that carried no
    // name-values at all, which the known-object path below keeps rather than
    // blanks.
    let attachment_item = object.attachment_item_id();
    let category = classify(object);
    let shape = ShapeFingerprint::of(object);
    let transform = object_transform(object, is_root, state.origin);
    // The parent's entity, if its root is already tracked (looked up before the
    // mutable borrow of the object's own entry below). A root has no parent, and
    // an attachment is left for the skeleton-joint parenting path — both `None`.
    let parent_entity = if is_root || attachment_point.is_some() {
        None
    } else {
        state.objects().get(&parent).map(|root| root.entity)
    };
    // Whether this object is worn on a HUD (itself or via its linkset root). Two
    // things need it: a rigged mesh on a HUD is built as static HUD geometry
    // rather than skinned to a body skeleton (the warm-cache mesh build needs it
    // up front; the cold-cache decode path derives it once the object is
    // tracked), and a HUD face's material is mutated in place (forced fullbright)
    // so HUD faces never intern.
    let is_hud = object_in_hud_attachment(state, attachment_point, is_root, parent);
    // Whether this object is (part of) any attachment, HUD or not — which
    // `@setcam_textures` leaves drawn with its own textures.
    let is_worn = object_in_attachment(state, attachment_point, is_root, parent);
    // The object-level inputs of the per-face material-intern decision, threaded
    // into every face build this update runs (and retained by the deferred mesh /
    // sculpt / LOD rebuilds).
    build.intern = MaterialInternContext::for_object(object, is_hud, is_worn);
    // The forced texture came or went since this object's faces were built: the
    // re-emitted update is to rebuild them even though its texture entry is
    // the one they were built from.
    let retexture = state.take_retexture(scoped);

    // The per-block components (light P25.1, particles P30.1, flexi P32.1,
    // reflection probe P33) are derived from the object where they are applied
    // — the spawn path below, and the known-object path's block refresh (which
    // a motion-only update skips entirely, derivations included).

    // The crosshair pick tool's identity for this object (full id, mesh/sculpt
    // asset, Second Life scale/position), refreshed with each update.
    let debug_info = ObjectDebugInfo::new(
        object.full_id.uuid(),
        mesh_key(object)
            .map(|key| key.uuid())
            .or_else(|| sculpt_key(object).map(|(key, _type)| key.uuid())),
        [object.scale.x, object.scale.y, object.scale.z],
        [
            object.motion.position.x,
            object.motion.position.y,
            object.motion.position.z,
        ],
        object.shape,
    );
    // The Second Life transform mirror the object-editing surfaces read (and
    // the frame an edit sends back over `MultipleObjectUpdate`).
    let sl_motion = ObjectSlMotion {
        position: object.motion.position.clone(),
        rotation: object.motion.rotation.clone(),
        scale: object.scale.clone(),
        is_root,
        attachment: attachment_point.is_some(),
    };

    // A tracked object whose entity was despawned out from under us leaves a stale
    // entry: Bevy's recursive despawn takes a linkset child — or a worn attachment
    // hanging off an avatar's skeleton-joint node — the instant its parent despawns
    // (a linkset root removed, or an avatar that left), and that hierarchy despawn
    // does not run our own `remove_object`, so nothing drops the entry from the map.
    // Re-inserting on its dead (and, once the slot is reused, generation-mismatched)
    // entity is the `bevy_ecs::error::handler` "Entity despawned" warning this fixes.
    // An objects.rs entity only dies via `remove_object` (which cleans the map) or a
    // parent's hierarchy despawn, so a dead tracked entity means the object's parent
    // is gone: drop the stale entry and fall through to the spawn path, re-creating
    // it if the simulator still streams it (else its imminent `KillObject` reaps it).
    if let Some(stale) =
        state.drop_stale_tracked_entity(scoped, |entity| build.commands.get_entity(entity).is_ok())
    {
        // The stale entry's deferred builds went with the entity Bevy despawned —
        // they are a component on it — so there is nothing to drop by name here.
        debug!(
            "object {scoped}: tracked entity {stale:?} was despawned externally (parent hierarchy gone); respawning"
        );
    }

    if let Some(mut existing) = state.tracked_mut(&scoped) {
        // A known object: re-place it and refresh its classification (a
        // motion-only update stops here — the geometry is untouched). The scale
        // rides the geometry holder, refreshed here so a live resize is applied
        // without a re-tessellation.
        // The pose transforms go through `set_if_neq` via `entry`, NOT a plain
        // `insert`: re-inserting an identical `Transform` marks it changed,
        // which dirties the whole transform tree above the object — for a worn
        // (HUD) object whose script draws a steady update stream, that reverted
        // the wearer's driver-written joint globals to rest every update and
        // pinned the pose gate awake.
        build
            .commands
            .entity(existing.entity)
            .entry::<Transform>()
            .and_modify(move |mut current| {
                current.set_if_neq(transform);
            })
            .or_insert(transform);
        // The pick/edit mirrors go through `set_if_neq` too: they genuinely
        // change on every motion packet for a mover, but a repeated identical
        // update (a select echo on a static object) must not mark them changed.
        build
            .commands
            .entity(existing.entity)
            .entry::<ObjectDebugInfo>()
            .and_modify(move |mut current| {
                current.set_if_neq(debug_info);
            })
            .or_insert(debug_info);
        let sl_motion_modify = sl_motion.clone();
        build
            .commands
            .entity(existing.entity)
            .entry::<ObjectSlMotion>()
            .and_modify(move |mut current| {
                current.set_if_neq(sl_motion_modify);
            })
            .or_insert(sl_motion);
        let holder = holder_transform(object, category);
        build
            .commands
            .entity(existing.geometry)
            .entry::<Transform>()
            .and_modify(move |mut current| {
                current.set_if_neq(holder);
            })
            .or_insert(holder);
        // A texture-only change (same shape, a new `TextureEntry` from a retexture
        // in-world or the sim's echo of the build floater's `ObjectImage` send)
        // re-tessellates too: the per-face materials (tint / repeats / offset /
        // rotation / glow / shiny / fullbright) and the planar-texgen UVs are baked
        // at build time, so rebuilding the faces is what makes a texture edit show.
        // Guarded on a non-empty incoming entry, since a terse motion update carries
        // none and must not be read as "cleared to empty".
        // A face's drawn texture changing with `@setcam_textures` re-tessellates
        // the same way ([`retexture_on_forced_texture_change`]).
        let texture_changed = retexture
            || (!object.texture_entry.is_empty() && object.texture_entry != existing.texture_entry);
        // Whether this update re-tessellates (rebuilds the faces / face materials) —
        // captured here, before `existing.shape` is overwritten below, so it can be
        // returned as this call's "built geometry" verdict for the spawn budget.
        let rebuilt = existing.shape != shape || texture_changed;
        // The terse-update fast path: a motion-only update (the overwhelmingly
        // most frequent object event — every mover at up to sim frame rate)
        // changes none of the per-block component inputs, so the whole helper
        // cascade below — and each absent block's no-op remove command — is
        // skipped. The merged snapshot semantics make the comparison exact:
        // sl-proto re-emits the full cached object, so an unchanged block is
        // byte-identical to the one last applied.
        let refresh_blocks = rebuilt
            || existing.non_motion_blocks_changed(object, is_root, parent, attachment_point);
        if refresh_blocks {
            build.commands.entity(existing.entity).insert(SceneObject {
                scoped_id: scoped,
                category,
            });
            // Keep the world-root marker in step with a live relink/unlink so
            // [`recenter_objects`] re-bases exactly the roots (a child that just
            // became a root gains it; a root demoted to a child loses it) — an
            // is_root change always lands here via the fingerprint.
            sync_world_root_marker(existing.entity, is_root, build.commands);
            apply_render_materials(existing.geometry, scoped, object, build.commands);
            apply_texture_animation(existing.geometry, object, build.commands);
            // The faces stay, but a later level-of-detail rebuild must build them
            // as this update describes them (a rebuild below replaces the whole
            // record anyway).
            if !rebuilt {
                let intern = build.intern.clone();
                build
                    .commands
                    .entity(existing.entity)
                    .entry::<ObjectBuilds>()
                    .and_modify(move |mut builds| builds.refresh_intern(&intern));
            }
            // The light (P25.1) / particle (P30.1) / flexi (P32.1) / probe
            // (P33) blocks: each helper inserts its component when the block is
            // present and removes it when absent, so one toggled off / retuned
            // in-world is reflected.
            apply_light(existing.entity, light_from_object(object), build.commands);
            apply_particles(
                existing.entity,
                particles_from_object(object),
                build.commands,
            );
            apply_flexi(existing.entity, flexi_from_object(object), build.commands);
            apply_reflection_probe(
                existing.entity,
                reflection_probe_from_object(object),
                build.commands,
            );
            // Attach / refresh / drop the physics body marker (P31.2) so a prim
            // toggled physical is driven kinematically.
            apply_physics(existing.entity, object, build.commands);
            // Mirror the object's floating text (`llSetText`, viewer-hover-text)
            // so a script setting / changing / clearing it is reflected live.
            apply_floating_text(existing.entity, object, is_hud, build.commands);
        } else {
            // Motion-only: a physical mover still needs its authoritative
            // motion snapshot re-seeded (a fresh `PhysicalObject` insert
            // restarts the dead-reckoning); the physics flag itself is known
            // unchanged, so the non-physical case pays nothing.
            refresh_physical_motion(existing.entity, object, build.commands);
        }
        // A spin (`llTargetOmega`) is part of the motion, so a motion-only update
        // starts, retunes and stops one too.
        apply_spin(existing.entity, object, build.commands);
        if rebuilt {
            // A genuine shape (or category) change, or a texture change:
            // re-tessellate the object's faces. A category change is subsumed
            // here, since the fingerprint covers pcode and the sculpt/mesh key.
            debug!("object {scoped} shape/texture changed; re-tessellating");
            // The faces it has now, offered to the faces it is about to have, so a
            // re-texture or a shape tweak re-describes the entities the scene
            // already knows rather than swapping in nameless new ones
            // ([[viewer-prim-rebuild-drops-a-click]]).
            build.reuse = FaceReuse::of(&existing.face_entities, faces);
            let geometry_build =
                build_object_geometry(object, category, existing.geometry, is_hud, build);
            // Seed or clear the flexi chain state (P32.2): a prim that is (still) flexi
            // gets a fresh chain at the new softness / geometry; one toggled rigid drops
            // it so [`simulate_flexi`] stops driving stale faces.
            apply_flexi_sim(
                existing.entity,
                geometry_build.flexi_chain,
                object,
                &geometry_build.face_entities,
                build.commands,
            );
            // Whatever the new geometry did not claim is a face this object no
            // longer has (a category change, a cut that dropped one) and goes.
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            existing.face_entities = geometry_build.face_entities;
            // The geometry was re-requested from scratch; any prior deferred build
            // is stale (the mesh key, scale, or category may have changed) and the
            // whole record is replaced by what the new build asked for: a
            // cold-cache mesh's fetch, a warm-cache mesh's LOD-rebuild inputs
            // (built now, so `mesh_rebuild` is set from the build — the
            // stuck-low-LOD fix), a plain prim's re-tessellation inputs (P21.3), a
            // tree's (P26.2). An object that changed category drops the rebuild
            // inputs it no longer has (each is `None`), and one that now needs no
            // deferred work at all drops its entry entirely.
            set_object_builds(existing.entity, geometry_build.builds, build.commands);
            existing.prim_lod = INITIAL_MANAGED_PRIM_LOD;
            existing.tree_tier = INITIAL_TREE_TIER;
            existing.shape = shape;
        }
        // Reconcile parenting: an object relinked to a root becomes a child of
        // it; an unlinked one (now a root) drops its parent. A child whose new
        // root is not tracked yet is left parentless until it arrives. An
        // attachment keeps its skeleton-joint parent (managed by
        // `rigged_attachments::adopt_pending_attachments`) rather than reconciling
        // a linkset root.
        if attachment_point.is_none() {
            let parent_changed = existing.parent != parent;
            reconcile_parent(
                &mut existing,
                is_root,
                parent_entity,
                parent_changed,
                build.commands,
            );
        }
        existing.parent = parent;
        existing.is_root = is_root;
        existing.attachment_point = attachment_point;
        // The item id follows the attachment, not the update: an object that is
        // no longer an attachment has none (the reference nulls it on detach),
        // and one whose update carried no name-values keeps the last it named
        // rather than losing it to a compressed update that omitted them.
        if attachment_point.is_none() {
            existing.attachment_item = None;
        } else if attachment_item.is_some() {
            existing.attachment_item = attachment_item;
        }
        existing.animated = is_animated_object(object);
        existing.full_key = object.full_id;
        existing.update_flags = object.update_flags;
        existing.click_action = object.click_action;
        existing.material = object.material;
        existing.extra = object.extra.clone();
        // The update's blocks are applied, local echo or not: the next update
        // compares with what it brought.
        existing.local_echo = false;
        existing.texture_animation = object.texture_animation;
        existing.particles.clone_from(&object.particles);
        existing.text.clone_from(&object.text);
        existing.text_color = object.text_color;
        existing.scale = Vec3::new(object.scale.x, object.scale.y, object.scale.z);
        // Retain the current texture entry / media URL for the Texture-tab editor.
        // A terse (motion-only) update carries neither, so both are refreshed only
        // when a full update brings a texture entry — keeping the last known media
        // URL rather than letting a terse update blank it.
        if !object.texture_entry.is_empty() {
            existing.texture_entry.clone_from(&object.texture_entry);
            existing.media_url = object.media_url.as_ref().map(url::Url::to_string);
        }
        return rebuilt;
    }

    // A new object: spawn its entity, parent it if its root is already present,
    // and adopt any of its children that arrived first.
    // Tag the object's whole subtree with the reflection-probe render layers so
    // probe capture cameras (which are off the main layer, to keep the sun from
    // building shadow cascades for them) can see it: an avatar is dynamic content,
    // everything else static world geometry. A HUD attachment overrides this back
    // to the HUD layer when it is routed (see the avatar layer's
    // `rigged_attachments::route_hud_attachment`).
    let probe_layers = match category {
        ObjectCategory::Avatar => dynamic_render_layers(),
        _ => world_geom_render_layers(),
    };
    let entity = build
        .commands
        .spawn((
            SceneObject {
                scoped_id: scoped,
                category,
            },
            debug_info,
            sl_motion,
            transform,
            // The per-face child meshes carry `Visibility` (required by
            // `Mesh3d`); the object entity needs it too so Bevy's visibility
            // propagation down the linkset hierarchy stays consistent.
            Visibility::default(),
            Propagate(probe_layers),
        ))
        .id();
    // A fresh root carries the re-base marker (see [`recenter_objects`]); a child
    // / attachment does not (its parent re-bases it).
    sync_world_root_marker(entity, is_root, build.commands);
    let parented = match parent_entity {
        Some(root_entity) => {
            build.commands.entity(entity).insert(ChildOf(root_entity));
            true
        }
        None => false,
    };
    // A light-source prim carries its decoded light block (P25.1); a plain prim
    // gets nothing.
    apply_light(entity, light_from_object(object), build.commands);
    // A particle-source prim carries its decoded particle system (P30.1); a plain
    // prim gets nothing.
    apply_particles(entity, particles_from_object(object), build.commands);
    // A flexi prim carries its decoded flexible-object block (P32.1); a rigid prim
    // gets nothing.
    apply_flexi(entity, flexi_from_object(object), build.commands);
    // A reflection-probe prim carries its decoded probe block (P33); any other
    // object gets nothing.
    apply_reflection_probe(entity, reflection_probe_from_object(object), build.commands);
    // A server-flagged physical root prim gets the kinematic-body marker (P31.2);
    // any other object gets nothing (the marker's absence is the signal).
    apply_physics(entity, object, build.commands);
    // A prim a script spins (`llTargetOmega`) gets the spin the view layer turns
    // it by.
    apply_spin(entity, object, build.commands);
    // Mirror the object's floating text (`llSetText`, viewer-hover-text) onto the
    // fresh entity so [`crate::hover_text`] spawns its billboard.
    apply_floating_text(entity, object, is_hud, build.commands);
    // The geometry holder: a child of the object entity carrying only the object's
    // scale, so the object's own faces are scaled while linkset children (which
    // parent to the object entity, not this) are not.
    let geometry = build
        .commands
        .spawn((
            GeometryHolder,
            holder_transform(object, category),
            Visibility::default(),
            ChildOf(entity),
        ))
        .id();
    apply_render_materials(geometry, scoped, object, build.commands);
    apply_texture_animation(geometry, object, build.commands);
    // A plain prim tessellates immediately; a mesh or sculpt requests its asset and
    // builds its geometry now if already decoded, else on decode; an avatar grows
    // its placeholder in a later phase.
    // A first build: the object has no faces yet, so nothing to hand back.
    build.reuse = FaceReuse::none();
    let geometry_build = build_object_geometry(object, category, geometry, is_hud, build);
    // A flexi prim carries its seeded chain state so [`simulate_flexi`] can drive it
    // (P32.2); a rigid prim gets nothing.
    apply_flexi_sim(
        entity,
        geometry_build.flexi_chain,
        object,
        &geometry_build.face_entities,
        build.commands,
    );
    let face_entities = geometry_build.face_entities;
    // What this build still owes: a cold-cache mesh / sculpt's fetch (`pending`),
    // a warm-cache mesh's LOD-rebuild inputs (`mesh_rebuild` — set only when the
    // mesh built immediately, since a cold-cache one has it set on decode in
    // `apply_object_meshes`), a plain prim's re-tessellation inputs
    // (`prim_rebuild`, first tessellated at the coarse placeholder level), and a
    // tree's regeneration inputs (`tree_rebuild`), a sculpt's re-stitch inputs
    // (`sculpt_rebuild`). An object that owes none — an avatar, a grass clump —
    // gets no entry at all.
    set_object_builds(entity, geometry_build.builds, build.commands);
    state.insert_tracked(
        scoped,
        TrackedObject {
            entity,
            full_key: object.full_id,
            geometry,
            shape,
            parent,
            is_root,
            parented,
            attachment_point,
            attachment_item,
            owner_id: AgentKey::from(object.owner_id),
            update_flags: object.update_flags,
            click_action: object.click_action,
            material: object.material,
            extra: object.extra.clone(),
            face_entities,
            prim_lod: INITIAL_MANAGED_PRIM_LOD,
            tree_tier: INITIAL_TREE_TIER,
            animated: is_animated_object(object),
            texture_entry: object.texture_entry.clone(),
            media_url: object.media_url.as_ref().map(url::Url::to_string),
            texture_animation: object.texture_animation,
            particles: object.particles.clone(),
            text: object.text.clone(),
            text_color: object.text_color,
            scale: Vec3::new(object.scale.x, object.scale.y, object.scale.z),
            local_echo: false,
        },
    );
    debug!(
        "spawned object {scoped} ({category:?}); {} tracked",
        state.objects().len()
    );
    // The object layer's leg of the `SL_VIEWER_LOG_ATTACHMENT_BIND=1` trace: a
    // worn object that never appears is otherwise silent everywhere, and this
    // line is what tells "the simulator never streamed it" apart from "it
    // arrived and the avatar layer could not seat it" (roadmap
    // viewer-prim-attachment-worn-but-not-rendered).
    if let Some(point_id) = attachment_point
        && sl_viewer_world_api::log_attachment_bind_enabled()
    {
        info!(
            "worn object {scoped} arrived ({category:?}) on point {point_id}, worn by object \
             {parent}"
        );
    }
    if is_root {
        adopt_pending_children(state, scoped, entity, build.commands);
    }
    // A new object always built its geometry (spawned its faces).
    true
}

/// Reconcile a known object's Bevy parenting with its current linkset role,
/// updating both the `ChildOf` relationship and the entry's `parented` flag.
///
/// A now-root object drops any `ChildOf`; a child whose (possibly new) root is
/// tracked is parented to it; a child whose root is not tracked yet is left
/// parentless (to be adopted once the root arrives).
fn reconcile_parent(
    existing: &mut TrackedObject,
    is_root: bool,
    parent_entity: Option<Entity>,
    parent_changed: bool,
    commands: &mut Commands,
) {
    if is_root {
        if existing.parented {
            commands.entity(existing.entity).remove::<ChildOf>();
            existing.parented = false;
        }
        return;
    }
    match parent_entity {
        Some(root_entity) => {
            // Re-inserting `ChildOf` on an already-parented child marks the
            // hierarchy changed — for a moving vehicle's children that used to
            // be one re-insert per motion packet — so only (re)parent when not
            // yet parented or when the update actually moved it to a new root
            // (a relink arrives with `parented` still true).
            if !existing.parented || parent_changed {
                commands
                    .entity(existing.entity)
                    .insert(ChildOf(root_entity));
                existing.parented = true;
            }
        }
        None => {
            if existing.parented {
                commands.entity(existing.entity).remove::<ChildOf>();
                existing.parented = false;
            }
        }
    }
}

/// Parent every already-spawned child of the just-arrived root `scoped` (entity
/// `root_entity`) that was waiting for it.
fn adopt_pending_children(
    state: &mut ObjectState,
    scoped: ScopedObjectId,
    root_entity: Entity,
    commands: &mut Commands,
) {
    // An attachment parents to its avatar's skeleton joint, not the linkset root
    // entity — `rigged_attachments::adopt_pending_attachments` handles it
    // (P16.1). Read off the root's own child list rather than scanned out of the
    // whole table, and copied out before any child is taken mutably.
    let waiting: Vec<ScopedObjectId> = state
        .children_of(&scoped)
        .iter()
        .filter(|child| {
            state
                .objects()
                .get(child)
                .is_some_and(|tracked| !tracked.parented && tracked.attachment_point.is_none())
        })
        .copied()
        .collect();
    for child in waiting {
        let Some(mut tracked) = state.tracked_mut(&child) else {
            continue;
        };
        commands.entity(tracked.entity).insert(ChildOf(root_entity));
        tracked.parented = true;
    }
}

/// Build the deferred geometry of every mesh object waiting on a mesh that just
/// decoded: for each [`MeshDecoded`], spawn the submesh entities of every tracked
/// object pending on that key (texturing them via the Phase 6 pipeline). A decode
/// that failed leaves the objects geometry-less (they keep waiting until a later
/// update re-requests the mesh).
///
/// Budgeted: freshly decoded keys park in [`PendingDecodedMeshes`] and drain
/// under the shared [`MeshUploadBudget`], so a decode burst (a cache-warm
/// login resolves everything at once) builds a few keys per frame instead of
/// the whole backlog in one. Deferral is safe — the apply reads the store's
/// current (newest) block when its key's turn comes.
pub fn apply_object_meshes(
    mut decoded: MessageReader<MeshDecoded>,
    mut pending_keys: ResMut<PendingDecodedMeshes>,
    mut budget: ResMut<MeshUploadBudget>,
    mut state: ResMut<ObjectState>,
    faces: FaceIds,
    mut builds: PendingBuilds,
    mut stores: GeometryStores,
) {
    let build = &mut stores.build();
    for &MeshDecoded(key) in decoded.read() {
        pending_keys.requeue(key);
    }
    let mut scans = 0_usize;
    while budget.remaining > 0 && scans < GEOMETRY_APPLY_SCAN_CAP {
        let Some(key) = pending_keys.queue.pop_front() else {
            break;
        };
        let _was_queued = pending_keys.queued.remove(&key);
        scans = scans.saturating_add(1);
        let Some(mesh) = build.mesh_manager.decoded(key).map(Arc::clone) else {
            // The fetch failed: objects pending on this key stay geometry-less.
            continue;
        };
        // A rigged mesh (a mesh carrying a skin block) is worn by an avatar — or is
        // an animesh (Phase 29) — and so is not built as a static child: it must be
        // skinned to a skeleton. It defers to the avatar layer, which finds its
        // wearer by walking the parent chain to an avatar root — or, finding the
        // chain ends at an ordinary in-world root, hands it back here as static
        // geometry (`PendingMesh::in_world_rig`).
        let is_rigged = build.mesh_manager.skin(key).is_some();
        // The objects this key resolves for, snapshotted before any of them is
        // built: those waiting on its first build, and those already built from it
        // whose stored block the mesh store just swapped for another level of
        // detail. The two sets are disjoint (the first has a pending build, the
        // second none), and taking both up front keeps an object that builds here
        // from being rebuilt again by the LOD pass in the same turn.
        let waiting = builds.scoped_pending_on(
            |pending| matches!(pending, PendingGeometry::Mesh(build) if build.key == key),
        );
        let swapped = builds.scoped_mesh_rebuild_on(key);
        // …except on a HUD (P35.1), which has no skeleton: the reference viewer
        // warns the user outright that a rigged mesh does not belong on a HUD
        // (the `RiggedMeshAttachedToHUD` notification). Binding it would skin its
        // submeshes onto the wearer's *in-world* body root — dragging the HUD back
        // into the world scene this phase routes it out of — so a HUD-worn rigged
        // mesh is built as static geometry in the HUD's own space instead.
        let hud_rigged: HashSet<ScopedObjectId> = if is_rigged {
            waiting
                .iter()
                .map(|&(scoped, _entity)| scoped)
                .filter(|&scoped| in_hud_attachment(&state, scoped))
                .collect()
        } else {
            HashSet::new()
        };
        if !hud_rigged.is_empty() {
            warn!(
                "rigged mesh {key} is worn on a HUD: building it as static HUD geometry \
                 (the reference viewer warns the user this is unsupported)"
            );
        }
        // First build: an object pending on this mesh key. A build pending on a
        // *different* asset (another mesh, or a sculpt) was never collected.
        for (scoped, entity) in waiting {
            let Some(PendingGeometry::Mesh(pending)) = builds.take_pending(entity) else {
                continue;
            };
            // An in-world rigged mesh was handed back here by the avatar layer
            // once it found no wearer and no animated object to bind to; it
            // builds as static geometry, like any other mesh.
            if is_rigged && !hud_rigged.contains(&scoped) && !pending.in_world_rig {
                // Defer the skinned build to `apply_rigged_attachments`. This is
                // gated on the mesh being rigged, NOT on `attachment_point`: an
                // attachment's point can arrive in a later update than the mesh
                // decode, and that race used to strand a far / late-rezzing
                // avatar's body in a static, un-skinned T-pose with coarse,
                // pixel-area-managed textures that never recovered on approach
                // (R22). The rigged bind resolves the wearer by parent chain, so
                // it does not need the point. A rigged mesh's skinned transform
                // also cannot be ranked by the pixel-area pass, so its geometry
                // must render at the finest block and never be LOD reduced —
                // upgrade it now in case its worn status was unknown when the
                // fetch began and it started on the managed, coarse-block path.
                build.mesh_manager.upgrade_to_finest(key);
                builds.set_pending(
                    entity,
                    PendingGeometry::RiggedMesh(PendingRiggedMesh { mesh: pending }),
                );
                continue;
            }
            let Some(tracked) = state.objects().get(&scoped) else {
                continue;
            };
            let geometry = tracked.geometry;
            // A mesh object waiting on its asset normally has no faces yet, but one
            // whose *key* changed (a re-textured or re-shaped mesh) is re-pending
            // with the previous mesh's faces still standing: offer them, and drop
            // whatever the new block does not claim.
            build.reuse = FaceReuse::of(&tracked.face_entities, &faces);
            build.intern = pending.intern.clone();
            let face_entities = build_mesh_submeshes(
                &mesh,
                key,
                &pending.texture_entry,
                pending.scale,
                geometry,
                pending.priority,
                build,
            );
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            budget.remaining = budget.remaining.saturating_sub(1);
            debug!("built mesh {key}: {} submesh entities", face_entities.len());
            if let Some(mut tracked) = state.tracked_mut(&scoped) {
                tracked.face_entities = face_entities;
            }
            // Remember how to rebuild on a later LOD swap (P21.2); a rigged
            // mesh (handled above) is boosted and never LOD managed.
            builds.set_mesh_rebuild(entity, pending);
        }
        // LOD swap (P21.2): these objects already built this static mesh, and the
        // store just swapped its geometry to a different level of detail. Rebuild
        // each submesh from the new block, on the entity that drew it. A rigged
        // mesh is never LOD managed, so a rigged key swaps nothing.
        if is_rigged {
            continue;
        }
        for (scoped, entity) in swapped {
            let Some(rebuild) = builds
                .get(entity)
                .and_then(|entry| entry.mesh_rebuild.as_ref())
            else {
                continue;
            };
            let texture_entry = rebuild.texture_entry.clone();
            let scale = rebuild.scale;
            let priority = rebuild.priority;
            let intern = rebuild.intern.clone();
            let Some(mut tracked) = state.tracked_mut(&scoped) else {
                continue;
            };
            let geometry = tracked.geometry;
            // The level changes, the faces do not: each submesh re-describes the
            // entity that drew it, so a prim mid-LOD-swap stays pickable and keeps
            // every per-face component ([[viewer-object-face-entity-respawn-churn]]).
            build.reuse = FaceReuse::of(&tracked.face_entities, &faces);
            build.intern = intern;
            tracked.face_entities =
                build_mesh_submeshes(&mesh, key, &texture_entry, scale, geometry, priority, build);
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            budget.remaining = budget.remaining.saturating_sub(1);
            debug!(
                "rebuilt mesh {key} at new LOD: {} submesh entities",
                tracked.face_entities.len()
            );
        }
    }
}

/// Re-tessellate every client-tessellated object whose pixel-area-selected
/// [`PrimLod`] just changed (P21.3): drain the [`PrimLodTargets`] the
/// render-priority driver filled this pass and, for each object whose desired
/// level differs from its current one, rebuild its faces at the new level —
/// re-describing the entities it already has rather than replacing them (the
/// `FaceReuse` pool).
///
/// Both **plain prims** and **sculpts** are client-tessellated and so both belong
/// here: a prim re-runs the shape sweep, a sculpt re-samples its decoded map onto
/// a grid sized for the new level. Which one an object is follows from the rebuild
/// inputs it carries — `prim_rebuild` for a prim, `sculpt_rebuild` for a sculpt,
/// never both — so there is no separate target map to keep in step.
///
/// The mirror of the mesh LOD swap in [`apply_object_meshes`], but with no async
/// fetch: the geometry is tessellated on the CPU here and now — through the
/// cross-instance [`GeometryCache`], so a level another instance of the same
/// shape (or the same sculpt map) already sits at revives its shared meshes
/// instead of re-tessellating (the camera-move LOD-thrash win). A target for an
/// object with neither set, an untracked (removed) one, or one already at the
/// desired level is a no-op.
pub fn apply_prim_lod(
    mut targets: ResMut<PrimLodTargets>,
    mut budget: ResMut<MeshUploadBudget>,
    mut state: ResMut<ObjectState>,
    builds: PendingBuilds,
    faces: FaceIds,
    mut stores: GeometryStores,
) {
    let build = &mut stores.build();
    // Budgeted so a tick's worth of re-tessellations spreads across frames
    // instead of a single command-flush spike (see `MeshUploadBudget`). Shared
    // with `apply_tree_lod`, which runs after and sees the remaining budget.
    let builds = retain_lod_budgeted(
        &mut targets.0,
        budget.remaining,
        |scoped, desired, remaining| {
            let Some(mut tracked) = state.tracked_mut(&scoped) else {
                return LodOutcome::Resolved;
            };
            let entity = tracked.entity;
            // Only a client-tessellated object carries rebuild inputs; a mesh or
            // avatar has none and is left untouched.
            let Some(rebuild) = builds
                .get(entity)
                .and_then(ObjectBuilds::client_tessellated)
            else {
                return LodOutcome::Resolved;
            };
            if tracked.prim_lod == desired {
                return LodOutcome::Resolved;
            }
            if remaining == 0 {
                return LodOutcome::Deferred;
            }
            let geometry = tracked.geometry;
            // The faces this object has now, offered to the ones it is about to
            // have at the new level: a re-tessellation re-describes the same face
            // entities rather than swapping in untagged replacements, so a click
            // landing on the rebuild frame still resolves
            // ([[viewer-prim-rebuild-drops-a-click]]).
            build.reuse = FaceReuse::of(&tracked.face_entities, &faces);
            // Each arm builds only once its replacement geometry is certain: a
            // sculpt's decoded map can have left the store since the first build,
            // and rebuilding before finding that out would leave it with no faces
            // at all. Without the map it keeps the faces — and the level — it has
            // until the map returns.
            tracked.face_entities = match rebuild {
                ClientTessellated::Prim(prim) => {
                    let shape = prim.shape;
                    build.intern = prim.intern.clone();
                    spawn_cached_prim_faces(
                        GeometryKey::Prim {
                            shape,
                            lod: desired,
                        },
                        || tessellate(&PrimShapeFloat::from_params(&shape), desired),
                        &prim.texture_entry,
                        prim.scale,
                        geometry,
                        prim.priority,
                        build,
                    )
                }
                ClientTessellated::Sculpt(sculpt) => {
                    let Some(map) = build.faces.store.get(sculpt.map).map(Arc::clone) else {
                        return LodOutcome::Resolved;
                    };
                    build.intern = sculpt.intern.clone();
                    build_sculpt_faces(
                        &SculptSource {
                            map: &map,
                            map_key: sculpt.map,
                            sculpt_type: sculpt.sculpt_type,
                            shape: sculpt.shape,
                            texture_entry: &sculpt.texture_entry,
                            scale: sculpt.scale,
                        },
                        geometry,
                        sculpt.priority,
                        desired,
                        build,
                    )
                }
            };
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            tracked.prim_lod = desired;
            debug!(
                "re-tessellated {scoped} at {desired:?}: {} faces",
                tracked.face_entities.len()
            );
            LodOutcome::Rebuilt
        },
    );
    budget.remaining = budget.remaining.saturating_sub(builds);
}

/// Regenerate each tree the render-priority driver picked a new `TreeTier` for
/// (P26.2) — the tree counterpart of [`apply_prim_lod`], sharing its
/// [`MeshUploadBudget`]. For any tree whose desired tier differs from its current
/// one, regenerates its face's branch / leaf geometry (or the
/// billboard imposter) at the new tier, up to the remaining per-frame budget.
pub fn apply_tree_lod(
    mut targets: ResMut<TreeLodTargets>,
    mut budget: ResMut<MeshUploadBudget>,
    mut state: ResMut<ObjectState>,
    builds: PendingBuilds,
    faces: FaceIds,
    mut stores: GeometryStores,
) {
    let build = &mut stores.build();
    // Budgeted from the shared `MeshUploadBudget`, spent after `apply_prim_lod`.
    let builds = retain_lod_budgeted(
        &mut targets.0,
        budget.remaining,
        |scoped, desired, remaining| {
            let Some(mut tracked) = state.tracked_mut(&scoped) else {
                return LodOutcome::Resolved;
            };
            let entity = tracked.entity;
            // Only a tree carries regeneration inputs; anything else is left untouched.
            let Some(rebuild) = builds
                .get(entity)
                .and_then(|entry| entry.tree_rebuild.as_ref())
            else {
                return LodOutcome::Resolved;
            };
            if tracked.tree_tier == desired {
                return LodOutcome::Resolved;
            }
            if remaining == 0 {
                return LodOutcome::Deferred;
            }
            let species = rebuild.species;
            let priority = rebuild.priority;
            let geometry = tracked.geometry;
            // A tier swap is a rebuild like any other: the tree's one face keeps
            // its entity, so it stays pickable across the change.
            build.reuse = FaceReuse::of(&tracked.face_entities, &faces);
            tracked.face_entities = build_tree_faces(species, desired, geometry, priority, build);
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            tracked.tree_tier = desired;
            debug!("regenerated tree {scoped} at {desired:?}");
            LodOutcome::Rebuilt
        },
    );
    budget.remaining = budget.remaining.saturating_sub(builds);
}

/// Build the deferred geometry of every sculpted prim waiting on a sculpt map
/// texture that just decoded: for each [`TextureDecoded`], stitch and spawn the
/// face of every tracked object pending on that key (texturing it via the Phase 6
/// pipeline). A decode that failed leaves the objects geometry-less (they keep
/// waiting until a later update re-requests the map).
///
/// This reads the same [`TextureDecoded`] stream as
/// [`apply_prim_textures`](crate::textures::apply_prim_textures) — the sculpt map
/// flows through the shared [`TextureManager`] like any face texture — but keys off
/// a *pending sculpt build* rather than a parked face material, so the two
/// consumers never contend for the same decoded texture.
///
/// Budgeted: decoded keys park in [`PendingDecodedSculpts`] and drain under
/// the shared [`MeshUploadBudget`] (and the per-frame scan cap, since most
/// decoded textures are not sculpt maps), spreading a decode burst's sculpt
/// tessellation across frames.
pub fn apply_object_sculpts(
    mut decoded: MessageReader<TextureDecoded>,
    mut pending_keys: ResMut<PendingDecodedSculpts>,
    mut budget: ResMut<MeshUploadBudget>,
    mut state: ResMut<ObjectState>,
    mut builds: PendingBuilds,
    faces: FaceIds,
    mut stores: GeometryStores,
) {
    let build = &mut stores.build();
    for &TextureDecoded(id) in decoded.read() {
        if pending_keys.queued.insert(id) {
            pending_keys.queue.push_back(id);
        }
    }
    if pending_keys.queue.is_empty() {
        return;
    }
    // Most decoded textures are ordinary face textures; when no sculpt build is
    // pending at all, the whole backlog is irrelevant — drop it with one scan
    // instead of burning the per-frame scan cap on it.
    if !builds.any_pending_on(|pending| matches!(pending, PendingGeometry::Sculpt(_))) {
        pending_keys.queue.clear();
        pending_keys.queued.clear();
        return;
    }
    let mut scans = 0_usize;
    while budget.remaining > 0 && scans < GEOMETRY_APPLY_SCAN_CAP {
        let Some(id) = pending_keys.queue.pop_front() else {
            break;
        };
        let _was_queued = pending_keys.queued.remove(&id);
        scans = scans.saturating_add(1);
        // The decoded sculpt-map pixels; clone the `Arc` out so the immutable
        // borrow of `manager` ends before the face build borrows it mutably.
        let Some(map) = build.faces.store.get(id).map(Arc::clone) else {
            // The fetch failed: sculpts pending on this map stay geometry-less.
            continue;
        };
        // Only the sculpts waiting on *this* map: a build pending on a different
        // asset (a mesh, or another sculpt map) is never collected, so it is
        // never taken and put back.
        let waiting = builds.scoped_pending_on(
            |pending| matches!(pending, PendingGeometry::Sculpt(sculpt) if sculpt.map == id),
        );
        for (scoped, entity) in waiting {
            // Take the pending build so a built object is not rebuilt.
            let Some(PendingGeometry::Sculpt(pending)) = builds.take_pending(entity) else {
                continue;
            };
            let Some(tracked) = state.objects().get(&scoped) else {
                continue;
            };
            let geometry = tracked.geometry;
            // A sculpt waiting on its map usually has no faces yet; one whose map
            // *changed* is re-pending with the previous map's face still standing,
            // so offer it rather than churning the entity.
            build.reuse = FaceReuse::of(&tracked.face_entities, &faces);
            build.intern = pending.intern.clone();
            let face_entities = build_sculpt_faces(
                &SculptSource {
                    map: &map,
                    map_key: pending.map,
                    sculpt_type: pending.sculpt_type,
                    shape: pending.shape,
                    texture_entry: &pending.texture_entry,
                    scale: pending.scale,
                },
                geometry,
                pending.priority,
                INITIAL_MANAGED_PRIM_LOD,
                build,
            );
            core::mem::take(&mut build.reuse).despawn_unused(build.commands);
            budget.remaining = budget.remaining.saturating_sub(1);
            debug!("built sculpt {id}: {} face entities", face_entities.len());
            // Hand the same inputs on as the sculpt's LOD-rebuild inputs, so the
            // pixel-area driver can re-stitch it as its on-screen size changes —
            // the cold-cache counterpart of what `build_object_geometry` sets when
            // the map was already decoded.
            builds.set_sculpt_rebuild(entity, pending);
            if let Some(mut tracked) = state.tracked_mut(&scoped) {
                tracked.face_entities = face_entities;
            }
        }
    }
}

/// A world ray resolved to an in-world object: what the right-click resolver
/// compares against the avatar pick, and what the open request carries.
#[derive(Debug, Clone)]
pub struct ObjectRayHit {
    /// The picked prim and its linkset resolution.
    pub summary: ObjectPickSummary,
    /// The surface the ray struck, in the picked object's own frame — carried
    /// into Touch (`llDetectedTouch*`) and Sit Here (the seat offset).
    pub surface: SurfaceInfo,
}

/// Everything an object pick reads, bundled as one [`SystemParam`] so the
/// right-click resolver adds a single parameter.
#[derive(Debug, SystemParam)]
pub struct ObjectPicker<'w, 's> {
    /// The tracked-object store, for the linkset walk.
    state: Res<'w, ObjectState>,
    /// Object identities, to resolve a hit entity to its object.
    scene: Query<'w, 's, &'static SceneObject>,
    /// Face markers + per-face texture placement, for the surface info.
    faces: Query<'w, 's, (&'static PrimFaceEntity, &'static FaceTextureDebug)>,
    /// Inherited visibility, so [`pick`](Self::pick) can do its own visibility
    /// test and admit exactly the fully-transparent faces the build tool must
    /// still be able to click.
    visible: Query<'w, 's, &'static InheritedVisibility>,
    /// The transparency-cull mark, which is what tells a face hidden because it
    /// is invisible from one hidden because something derendered it.
    culled: Query<'w, 's, &'static TransparencyCulled>,
    /// Parent links, to walk from a face entity up to its object.
    parents: Query<'w, 's, &'static ChildOf>,
    /// Globals, to carry the world hit into the object's own frame.
    globals: Query<'w, 's, &'static GlobalTransform>,
}

impl ObjectPicker<'_, '_> {
    /// Resolve `ray` to the nearest object it hits — an in-world object, or a
    /// worn (rigid) attachment ([`ObjectPickSummary::attachment`] tells the two
    /// apart) — or `None` when the first thing struck is neither (terrain, an
    /// avatar's own body). Deliberately first-hit-only, so an occluded object
    /// is not picked through whatever hides it.
    ///
    /// Only the **edit tool**'s click-select still resolves through this ray
    /// walk (`sl_viewer_edit::edit_selection`); the cursor picks (touch, menus,
    /// hover) moved to the GPU ID buffer (`sl_viewer_world_view::gpu_pick`).
    ///
    /// `exclude` is the HUD entity set: a HUD is screen-space and never a world
    /// pick (see [`resolve_hud_hit`](Self::resolve_hud_hit) for its own ray).
    pub fn pick(
        &self,
        ray: Ray3d,
        ray_cast: &mut MeshRayCast,
        exclude: &HashSet<Entity>,
    ) -> Option<ObjectRayHit> {
        // Reach a **fully transparent** face too — and only that kind of hidden
        // entity. The reference turns this pick transparent while the build
        // floater is open (`LLViewerWindow::pickImmediate`'s `in_build_mode &&
        // SelectInvisibleObjects`, on by default), and the edit tool's
        // click-select is this method's only caller, so an invisible root box
        // stays the clickable prim a builder needs. Everything else that is
        // hidden — a derendered avatar's body, a suppressed attachment — must
        // stay unpickable, so the visibility test moves into the filter rather
        // than being switched off wholesale.
        //
        // The admission reads the `TransparencyCulled` mark rather than
        // re-deriving the tint verdict, so a face the **glTF** half of the gate
        // hid — a PBR material at base-colour alpha zero, whose texture-entry
        // tint says nothing about it — is just as clickable as a legacy one.
        let world_filter = |entity: Entity| {
            if exclude.contains(&entity) {
                return false;
            }
            if self
                .visible
                .get(entity)
                .is_ok_and(|inherited| inherited.get())
            {
                return true;
            }
            self.culled.contains(entity)
        };
        let settings = MeshRayCastSettings::default()
            .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Any)
            .with_filter(&world_filter);
        let (entity, hit) = ray_cast.cast_ray(ray, &settings).first().cloned()?;
        self.resolve(entity, &hit)
    }

    /// Refine a GPU ID-buffer pick against the **one face entity** the ID
    /// buffer named: a single-entity ray test (a [`TargetedRayCast`] over just
    /// `entity`, so this is not a scene walk — a filtered `MeshRayCast` still
    /// broad-phases every mesh in the region) that recovers the exact struck
    /// surface — face index, ST/UV, position, normal — the touch / sit /
    /// menu paths carry. `None` when the ray unexpectedly misses the face
    /// (an alpha-cutout edge pixel the v1 pick treats as opaque).
    #[must_use]
    pub fn pick_entity(
        &self,
        ray: Ray3d,
        ray_cast: &TargetedRayCast,
        entity: Entity,
    ) -> Option<ObjectRayHit> {
        // The GPU pick already established visibility (it drew the pixel); the
        // refinement must not second-guess a per-view flag.
        let (entity, hit) = ray_cast.nearest(ray, [entity], TargetVisibility::Any)?;
        self.resolve(entity, &hit)
    }

    /// Resolve a **HUD** ray hit (the orthographic HUD ray cast,
    /// `sl_viewer_world_view::hud_pick::HudRayCast`) to the worn HUD attachment
    /// it struck: the same resolution as [`pick`](Self::pick) — only the agent's
    /// own HUDs are routed to the screen and visible, so a hit here is always an
    /// own worn object, which the resolver gives the attachment-self pie.
    #[must_use]
    pub fn resolve_hud_hit(
        &self,
        entity: Entity,
        hit: &bevy::picking::mesh_picking::ray_cast::RayMeshHit,
    ) -> Option<ObjectRayHit> {
        self.resolve(entity, hit)
    }

    /// The pick summary of an already-identified object — used by the resolver
    /// when the **avatar** pick lands on a worn rigged submesh, whose worn
    /// object is known by identity (`crate::objects::WornPickTarget`) rather
    /// than by this module's ray walk.
    #[must_use]
    pub fn summary_of(&self, scoped: ScopedObjectId) -> Option<ObjectPickSummary> {
        self.state.pick_summary(scoped)
    }

    /// Resolve one ray hit to its object: walk the entity hierarchy up to the
    /// [`SceneObject`], summarize its linkset, and package the struck surface.
    fn resolve(
        &self,
        entity: Entity,
        hit: &bevy::picking::mesh_picking::ray_cast::RayMeshHit,
    ) -> Option<ObjectRayHit> {
        // Walk up the linkset to the entity carrying the scene identity, exactly
        // as the left-click touch does.
        let mut current = entity;
        let scene = loop {
            if let Ok(scene) = self.scene.get(current) {
                break scene;
            }
            current = self.parents.get(current).ok()?.parent();
        };
        // An avatar is picked by its class-1 GPU pick tag, not here.
        if scene.category == ObjectCategory::Avatar {
            return None;
        }
        let summary = self.state.pick_summary(scene.scoped_id)?;
        let face = self.faces.get(entity).ok();
        let object_global = self.globals.get(current).ok()?;
        // An attachment's surface is stated in its own frame, a HUD having no
        // place in a region; anything standing in the world in the region's.
        let frame = if summary.attachment {
            SurfaceFrame::Object(object_global)
        } else {
            SurfaceFrame::Region
        };
        let surface = surface_info_from_hit(
            hit,
            face.map(|(marker, _tf)| marker.face_id),
            face.map(|(_marker, FaceTextureDebug(tf))| tf),
            frame,
        );
        Some(ObjectRayHit { summary, surface })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LodOutcome, ObjectCategory, ShapeFingerprint, classify, drain_budgeted, geometry_transform,
        holder_transform, object_transform, retain_lod_budgeted, tree_species_byte,
    };
    use bevy::math::Vec3;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        AgentKey, MeshKey, Object, RegionHandle, RegionLocalObjectId, SculptData, SculptOrMeshKey,
        TextureFace, TextureKey, Uuid, Vector, pcode,
    };
    use std::collections::{HashMap, VecDeque};

    /// The zero vector (`Vector` does not derive `Default`).
    const fn zero() -> Vector {
        Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }

    /// A minimal object with the given `pcode`, at a root position, no sculpt
    /// — the module-level [`fixture_object`](super::fixture_object), which the
    /// viewer's fixture world shares.
    fn bare_object(pcode: u8) -> Object {
        super::fixture_object(pcode)
    }

    /// An avatar object classifies as [`ObjectCategory::Avatar`].
    #[test]
    fn avatar_classifies_as_avatar() {
        assert_eq!(
            classify(&bare_object(pcode::AVATAR)),
            ObjectCategory::Avatar
        );
    }

    /// A plain prim (no sculpt/mesh params) classifies as [`ObjectCategory::Prim`].
    #[test]
    fn plain_prim_classifies_as_prim() {
        assert_eq!(
            classify(&bare_object(pcode::PRIMITIVE)),
            ObjectCategory::Prim
        );
    }

    /// A prim carrying a sculpt texture classifies as [`ObjectCategory::Sculpt`],
    /// and one carrying a mesh key as [`ObjectCategory::Mesh`].
    #[test]
    fn sculpt_and_mesh_classify_by_key() {
        let mut sculpt = bare_object(pcode::PRIMITIVE);
        sculpt.extra.sculpt = Some(SculptData {
            texture: SculptOrMeshKey::Sculpt(TextureKey::from(Uuid::from_u128(7))),
            sculpt_type: 1,
        });
        assert_eq!(classify(&sculpt), ObjectCategory::Sculpt);

        let mut mesh = bare_object(pcode::PRIMITIVE);
        mesh.extra.sculpt = Some(SculptData {
            texture: SculptOrMeshKey::Mesh(MeshKey::from(Uuid::from_u128(9))),
            sculpt_type: 5,
        });
        assert_eq!(classify(&mesh), ObjectCategory::Mesh);
    }

    /// A tree object (`PCODE_TREE` / `PCODE_NEW_TREE`) classifies as
    /// [`ObjectCategory::Tree`] and is rendered as procedural branch geometry
    /// (P26.2).
    #[test]
    fn tree_classifies_as_tree() {
        assert_eq!(classify(&bare_object(pcode::TREE)), ObjectCategory::Tree);
        assert_eq!(
            classify(&bare_object(pcode::NEW_TREE)),
            ObjectCategory::Tree
        );
    }

    /// A tree's species comes from its `Data` genome (the reference viewer's
    /// `mSpecies = mData[0]`), **not** its `state` byte: Second Life carries the
    /// species only in `Data` and leaves `state` zero, so reading `state`
    /// rendered every SL tree as species 0 ("Pine 1", a large evergreen).
    #[test]
    fn tree_species_reads_the_data_genome_not_state() {
        // SL: state is 0, the real species (15 = Fern) is in the Data genome.
        let mut sl_tree = bare_object(pcode::TREE);
        sl_tree.state = 0;
        sl_tree.data = vec![15];
        assert_eq!(tree_species_byte(&sl_tree), 15);

        // Data wins even when both are present (OpenSim packs the species into
        // both State and Data, so preferring Data is correct on both grids).
        let mut both = bare_object(pcode::TREE);
        both.state = 7;
        both.data = vec![7];
        assert_eq!(tree_species_byte(&both), 7);

        // A (degenerate) update with no Data defaults to species 0, as the
        // reference does — it never falls back to `state`, which for a tree is 0
        // on SL anyway and would only reintroduce the bug.
        let mut no_data = bare_object(pcode::TREE);
        no_data.state = 3;
        no_data.data = Vec::new();
        assert_eq!(tree_species_byte(&no_data), 0);
    }

    /// A grass object (`PCODE_GRASS`) classifies as [`ObjectCategory::Grass`] and
    /// is rendered as a procedural crossed-quad blade clump (P26.3).
    #[test]
    fn grass_classifies_as_grass() {
        assert_eq!(classify(&bare_object(pcode::GRASS)), ObjectCategory::Grass);
    }

    /// A grass clump's geometry is generated in absolute metres with the object
    /// scale folded into the blade spread, so — unlike a tree — its geometry holder
    /// applies no scale (an identity transform). Its shape fingerprint carries the
    /// clump-defining X/Y scale so a resize rebuilds the clump.
    #[test]
    fn grass_holder_is_identity_and_fingerprint_tracks_scale() {
        let object = bare_object(pcode::GRASS);
        let holder = holder_transform(&object, ObjectCategory::Grass);
        assert!(holder.scale.abs_diff_eq(Vec3::ONE, 1.0e-5));
        assert!(holder.translation.abs_diff_eq(Vec3::ZERO, 1.0e-5));
        // The fingerprint records the X/Y scale (bare_object is scale 2,3,4 → mm).
        let fingerprint = ShapeFingerprint::of(&object);
        assert_eq!(fingerprint.grass_spread, Some((2000, 3000)));
        // A resize changes the fingerprint, so the known-object path rebuilds it.
        let mut resized = object;
        resized.scale.x = 5.0;
        assert_ne!(ShapeFingerprint::of(&resized), fingerprint);
        // A non-grass object carries no grass spread (a resize never rebuilds it).
        assert_eq!(
            ShapeFingerprint::of(&bare_object(pcode::PRIMITIVE)).grass_spread,
            None
        );
    }

    /// A root object's world transform carries its region-local position into
    /// Bevy's Y-up world (Second Life `+Y`/north → Bevy `-Z`) and keeps its
    /// per-axis scale.
    #[test]
    fn root_transform_maps_to_world() {
        let object = bare_object(pcode::PRIMITIVE);
        // No origin known → no region offset (placed as if in the root region).
        let transform = object_transform(&object, true, None);
        // Second Life (10, 20, 30) → Bevy (x, z, -y) = (10, 30, -20).
        assert!(
            transform
                .translation
                .abs_diff_eq(Vec3::new(10.0, 30.0, -20.0), 1.0e-5)
        );
        // The object entity carries no scale (it would propagate to linkset
        // children); the scale rides the geometry holder instead.
        assert!(transform.scale.abs_diff_eq(Vec3::ONE, 1.0e-5));
        assert!(
            geometry_transform(&object)
                .scale
                .abs_diff_eq(Vec3::new(2.0, 3.0, 4.0), 1.0e-5)
        );
    }

    /// A root object in a **neighbour** region is offset onto that region's
    /// terrain: its region-local placement plus the region's global-metre offset
    /// from the scene origin. A child stays parent-relative and gets no offset.
    #[test]
    fn root_transform_offsets_a_neighbour_region() {
        // Origin at the SW corner (1024, 1024); the object's region is 256 m east.
        let origin = RegionHandle::new((1024_u64 << 32) | 1024);
        let mut object = bare_object(pcode::PRIMITIVE);
        object.region_handle = RegionHandle::new((1280_u64 << 32) | 1024);
        // Root: (10, 20, 30) → Bevy (10, 30, -20), plus +256 east (Bevy +X).
        let root = object_transform(&object, true, Some(origin));
        assert!(
            root.translation
                .abs_diff_eq(Vec3::new(266.0, 30.0, -20.0), 1.0e-4)
        );
        // A child is parent-relative — the neighbour offset must NOT apply (its
        // root already carries it).
        let child = object_transform(&object, false, Some(origin));
        assert!(
            child
                .translation
                .abs_diff_eq(Vec3::new(10.0, 20.0, 30.0), 1.0e-4)
        );
    }

    /// A child object's local transform stays in pure Second Life space (no axis
    /// swap), since the parent entity carries the basis change.
    #[test]
    fn child_transform_stays_in_sl_space() {
        let object = bare_object(pcode::PRIMITIVE);
        let transform = object_transform(&object, false, None);
        // The parent-relative offset is carried across verbatim.
        assert!(
            transform
                .translation
                .abs_diff_eq(Vec3::new(10.0, 20.0, 30.0), 1.0e-5)
        );
    }

    /// A motion-only change leaves the shape fingerprint equal, so no
    /// re-tessellation is triggered; changing a shape parameter changes it.
    #[test]
    fn fingerprint_ignores_motion_but_tracks_shape() {
        let object = bare_object(pcode::PRIMITIVE);
        let base = ShapeFingerprint::of(&object);

        let mut moved = object.clone();
        moved.motion.position.x = 999.0;
        moved.scale.x = 8.0;
        assert_eq!(
            base,
            ShapeFingerprint::of(&moved),
            "motion/scale must not count"
        );

        let mut reshaped = object.clone();
        reshaped.shape.profile_hollow = 12_345;
        assert_ne!(
            base,
            ShapeFingerprint::of(&reshaped),
            "a shape change must count"
        );
    }

    /// Flexi faces must stay ordinary `Aabb`-managed entities
    /// (`viewer-flexi-prim-picking`): a `NoFrustumCulling` opt-out means
    /// `calculate_bounds` never gives them an `Aabb` — and `MeshRayCast` reads
    /// the `Aabb` non-optionally, so an opted-out flexi is silently invisible
    /// to every world pick (left-click touch, the object pie menu) on top of
    /// never being culled. The per-frame mesh rewrite keeps the `Aabb` fresh
    /// instead (see `simulated_flexi_mesh_keeps_its_aabb_fresh` in
    /// `sl_viewer_kit::flexi`).
    #[test]
    fn flexi_faces_stay_aabb_managed() -> Result<(), Box<dyn core::error::Error>> {
        use crate::textures::{PrimTextures, TextureManager};
        use bevy::camera::visibility::NoFrustumCulling;
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{Assets, Mesh, Mesh3d, World};
        use sl_client_bevy::{FlexibleData, Priority};
        use sl_viewer_world_api::DecodedTextures;

        use sl_viewer_kit::face_material::FaceMaterial;

        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<DecodedTextures>();
        world.init_resource::<PrimTextures>();
        world.init_resource::<crate::meshes::MeshManager>();
        world.init_resource::<super::GeometryCache>();
        world.init_resource::<crate::material_cache::MaterialCache>();
        let parent = world.spawn_empty().id();

        let mut object = bare_object(pcode::PRIMITIVE);
        object.extra.flexible = Some(FlexibleData {
            softness: 2,
            tension: 1.0,
            air_friction: 2.0,
            gravity: 0.3,
            wind_sensitivity: 0.0,
            user_force: zero(),
        });

        let mut state: SystemState<super::GeometryStores> = SystemState::new(&mut world);
        let mut stores = state
            .get_mut(&mut world)
            .map_err(|error| format!("system params: {error}"))?;
        let build = &mut stores.build();
        build.intern =
            crate::material_cache::MaterialInternContext::for_object(&object, false, false);
        let (faces, _chain) = super::build_flexi_faces(&object, parent, Priority::IDLE, build);
        state.apply(&mut world);

        assert!(
            !faces.is_empty(),
            "a default prim must tessellate at least one flexi face"
        );
        for face in faces {
            assert!(world.get::<Mesh3d>(face).is_some(), "face without a mesh");
            assert!(
                world.get::<NoFrustumCulling>(face).is_none(),
                "a flexi face opted out of Aabb management — that makes it \
                 invisible to MeshRayCast and unpickable (viewer-flexi-prim-picking)"
            );
        }
        Ok(())
    }

    /// `@setcam_textures` draws an unworn prim's faces with its texture —
    /// marked [`ForcedFaceTexture`](super::ForcedFaceTexture), their own
    /// texture entry kept in `FaceTextureDebug` — and leaves a worn prim's
    /// faces their own.
    #[test]
    fn the_forced_texture_is_drawn_on_unworn_faces_only() -> Result<(), Box<dyn core::error::Error>>
    {
        use crate::textures::{PrimTextures, TextureManager};
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{Assets, Mesh, World};
        use sl_client_bevy::{PrimLod, Priority, TextureKey};
        use sl_viewer_kit::face_material::FaceMaterial;
        use sl_viewer_world_api::DecodedTextures;
        use sl_viewer_world_api::rlv::RlvRenderOverrides;

        let forced = TextureKey::from(Uuid::from_u128(0xF0));
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<DecodedTextures>();
        world.init_resource::<PrimTextures>();
        world.init_resource::<crate::meshes::MeshManager>();
        world.init_resource::<super::GeometryCache>();
        world.init_resource::<crate::material_cache::MaterialCache>();
        world.insert_resource(RlvRenderOverrides {
            forced_texture: Some(forced),
            silhouette_distance: None,
        });
        let parent = world.spawn_empty().id();
        let object = bare_object(pcode::PRIMITIVE);

        let build_faces = |world: &mut World, worn: bool| -> Result<Vec<_>, String> {
            let mut state: SystemState<super::GeometryStores> = SystemState::new(world);
            let mut stores = state
                .get_mut(world)
                .map_err(|error| format!("system params: {error}"))?;
            let build = &mut stores.build();
            build.intern =
                crate::material_cache::MaterialInternContext::for_object(&object, false, worn);
            let faces =
                super::build_prim_faces(&object, parent, Priority::IDLE, PrimLod::High, build);
            state.apply(world);
            Ok(faces)
        };

        let unworn = build_faces(&mut world, false)?;
        assert!(!unworn.is_empty(), "a default prim has faces");
        for face in unworn {
            assert_eq!(
                world.get::<super::ForcedFaceTexture>(face),
                Some(&super::ForcedFaceTexture(forced))
            );
            let own = world
                .get::<super::FaceTextureDebug>(face)
                .ok_or("a face keeps its own texture entry")?;
            assert_ne!(own.0.texture_id, forced, "its own texture is not replaced");
        }
        let worn = build_faces(&mut world, true)?;
        assert!(!worn.is_empty());
        for face in worn {
            assert!(world.get::<super::ForcedFaceTexture>(face).is_none());
        }
        Ok(())
    }

    /// The spawn budget spends only on geometry-builds, processes strictly FIFO, and
    /// leaves the overflow queued: a burst of five events (three builds) with a budget
    /// of two processes the first four (both builds plus the free cheap items between)
    /// and holds the third build back for the next frame.
    #[test]
    fn spawn_budget_charges_builds_only_and_preserves_fifo() {
        // (id, is_build): a build costs budget; a cheap item (move / remove) is free.
        let mut queue: VecDeque<(u32, bool)> = VecDeque::from(vec![
            (0, false),
            (1, true),
            (2, false),
            (3, true),
            (4, true),
        ]);
        let mut processed = Vec::new();
        let builds = drain_budgeted(&mut queue, 2, |item| {
            processed.push(item.0);
            item.1
        });
        assert_eq!(builds, 2, "stops after the second build");
        assert_eq!(
            processed,
            vec![0, 1, 2, 3],
            "FIFO: cheap items ahead of / between the budgeted builds are freed too"
        );
        assert_eq!(
            queue.into_iter().map(|item| item.0).collect::<Vec<_>>(),
            vec![4],
            "the third build waits for the next frame",
        );
    }

    /// Under budget, the whole backlog drains and nothing is left queued.
    #[test]
    fn spawn_budget_drains_the_whole_backlog_when_under_budget() {
        let mut queue: VecDeque<bool> = VecDeque::from(vec![true, false, true, false]);
        let builds = drain_budgeted(&mut queue, 10, |item| item);
        assert_eq!(builds, 2);
        assert!(queue.is_empty(), "the backlog fully drains");
    }

    /// Value convention for the LOD-budget tests: an **even** key is a free skip
    /// (resolved / already at the desired level), an **odd** key needs a rebuild.
    fn classify_lod(key: u32, remaining: usize, built: &mut Vec<u32>) -> LodOutcome {
        if key.is_multiple_of(2) {
            LodOutcome::Resolved
        } else if remaining == 0 {
            LodOutcome::Deferred
        } else {
            built.push(key);
            LodOutcome::Rebuilt
        }
    }

    /// The LOD budget spends only on rebuilds (free skips are removed for free),
    /// caps rebuilds at the budget, and keeps the over-budget rebuild targets in
    /// the map for a later frame while dropping every resolved one.
    #[test]
    fn lod_budget_charges_rebuilds_only_and_keeps_overflow() {
        // Keys 0..6: evens {0,2,4} are free skips, odds {1,3,5} need a rebuild.
        let mut map: HashMap<u32, u32> = (0..6).map(|key| (key, 0)).collect();
        let mut built = Vec::new();
        let builds = retain_lod_budgeted(&mut map, 2, |key, _value, remaining| {
            classify_lod(key, remaining, &mut built)
        });

        assert_eq!(builds, 2, "stops after the second rebuild");
        assert_eq!(built.len(), 2, "exactly two rebuilds ran");
        assert!(
            built.iter().all(|key| key % 2 == 1),
            "only rebuild (odd) keys were built, never a free skip",
        );
        assert_eq!(
            map.len(),
            1,
            "the third rebuild waits; all three free skips are dropped",
        );
        assert!(
            map.keys().all(|key| !key.is_multiple_of(2)),
            "the deferred target is an un-built (odd) rebuild, not a free skip",
        );
        assert!(
            map.keys().all(|key| !built.contains(key)),
            "the deferred target was not also built",
        );
    }

    /// Under budget, every rebuild is applied and the whole target map empties
    /// (both the rebuilds and the free skips are removed).
    #[test]
    fn lod_budget_applies_all_when_under_budget() {
        let mut map: HashMap<u32, u32> = (0..6).map(|key| (key, 0)).collect();
        let mut built = Vec::new();
        let builds = retain_lod_budgeted(&mut map, 10, |key, _value, remaining| {
            classify_lod(key, remaining, &mut built)
        });

        assert_eq!(builds, 3, "all three odd keys rebuilt");
        assert!(map.is_empty(), "nothing deferred, all skips dropped");
    }

    /// Repeated upserts for one still-queued object coalesce into a single
    /// queue slot holding the newest snapshot (every event carries a full
    /// merged snapshot, so only the newest matters), while a remove queued
    /// between two upserts blocks the merge so replay order stays
    /// upsert → remove → upsert.
    #[test]
    fn pending_object_events_coalesce_repeated_upserts() {
        let mut first = bare_object(pcode::PRIMITIVE);
        first.crc = 1;
        let mut second = bare_object(pcode::PRIMITIVE);
        second.crc = 2;
        let scoped = first.scoped_id();

        let mut pending = super::PendingObjectEvents::default();
        pending.push_upsert(&first);
        pending.push_upsert(&second);
        assert_eq!(
            pending.queue.len(),
            1,
            "the second upsert merged into the queued slot"
        );
        assert_eq!(
            super::pop_upsert_payload(&mut pending.payloads, scoped).map(|object| object.crc),
            Some(2),
            "the newest snapshot won"
        );
        assert!(
            pending.payloads.is_empty(),
            "the drained id's payload slot is dropped"
        );

        // An upsert queued behind a remove for the same id must not merge
        // across it — the replay must still remove before re-adding.
        pending.clear();
        pending.push_upsert(&first);
        pending.push_remove(scoped);
        pending.push_upsert(&second);
        assert_eq!(
            pending.queue.len(),
            3,
            "upsert → remove → upsert stays three ordered events"
        );
        assert_eq!(
            super::pop_upsert_payload(&mut pending.payloads, scoped).map(|object| object.crc),
            Some(1),
            "the pre-remove snapshot survives unmerged"
        );
        assert_eq!(
            super::pop_upsert_payload(&mut pending.payloads, scoped).map(|object| object.crc),
            Some(2),
            "the post-remove snapshot queues separately"
        );
    }

    /// The resources [`apply_object`](super::apply_object) takes, as one
    /// `SystemState` tuple (named to satisfy `type_complexity`).
    type ApplyParams<'w, 's> = (super::FaceIds<'w, 's>, super::GeometryStores<'w, 's>);

    /// Initialises every resource [`apply_one`] needs, so a bare
    /// [`World`](bevy::prelude::World) can run the real ingest path.
    fn seed_apply_resources(world: &mut bevy::prelude::World) {
        world.init_resource::<bevy::prelude::Assets<bevy::prelude::Mesh>>();
        world.init_resource::<bevy::prelude::Assets<sl_viewer_kit::face_material::FaceMaterial>>();
        world.init_resource::<crate::textures::TextureManager>();
        world.init_resource::<sl_viewer_world_api::DecodedTextures>();
        world.init_resource::<crate::textures::PrimTextures>();
        world.init_resource::<crate::meshes::MeshManager>();
        world.init_resource::<sl_viewer_kit::geometry_cache::GeometryCache>();
        world.init_resource::<crate::material_cache::MaterialCache>();
    }

    /// Runs one [`apply_object`](super::apply_object) — the real object-update
    /// ingest — and flushes its commands into `world`. Takes `world` as a
    /// parameter rather than capturing it, so a caller stays free to inspect or
    /// despawn between invocations.
    fn apply_one(
        world: &mut bevy::prelude::World,
        state: &mut super::ObjectState,
        object: &Object,
    ) -> Result<(), Box<dyn core::error::Error>> {
        use bevy::ecs::system::SystemState;

        let mut params: SystemState<ApplyParams> = SystemState::new(world);
        let (faces, mut stores) = params
            .get_mut(world)
            .map_err(|error| format!("system params: {error}"))?;
        super::apply_object(state, object, &faces, &mut stores.build());
        params.apply(world);
        Ok(())
    }

    /// A [`TrackedObject`](super::TrackedObject) stub for the stale-guard tests: a
    /// plain-prim root at `entity` / `geometry`, every other field at its spawn
    /// default. Only the `entity` field is under test.
    fn tracked_stub(
        object: &Object,
        entity: bevy::prelude::Entity,
        geometry: bevy::prelude::Entity,
    ) -> super::TrackedObject {
        super::TrackedObject {
            entity,
            full_key: object.full_id,
            geometry,
            shape: ShapeFingerprint::of(object),
            parent: object.scoped_id(),
            is_root: true,
            parented: false,
            attachment_point: None,
            attachment_item: None,
            owner_id: AgentKey::from(object.owner_id),
            update_flags: object.update_flags,
            click_action: object.click_action,
            material: object.material,
            extra: object.extra.clone(),
            texture_animation: object.texture_animation,
            particles: object.particles.clone(),
            text: object.text.clone(),
            text_color: object.text_color,
            face_entities: Vec::new(),
            prim_lod: super::INITIAL_MANAGED_PRIM_LOD,
            tree_tier: super::INITIAL_TREE_TIER,
            animated: false,
            texture_entry: Vec::new(),
            media_url: None,
            scale: bevy::prelude::Vec3::ONE,
            local_echo: false,
        }
    }

    /// The `AttachItemID` name-value reaches the tracked object through the real
    /// ingest, and follows the attachment rather than the update: it is kept
    /// across an update that names none (a compressed update may omit the
    /// name-values entirely) and dropped the moment the object stops being an
    /// attachment, which is where the reference nulls it too.
    #[test]
    fn the_attachment_item_id_survives_a_nameless_update_and_dies_with_the_attachment()
    -> Result<(), Box<dyn core::error::Error>> {
        use bevy::prelude::World;
        use sl_client_bevy::ObjectKey;

        use sl_viewer_world_api::rlv::is_temp_attachment;

        let own = Uuid::from_u128(0x7e_11_a2);
        let attached_to_right_hand = sl_proto::attachment_state_from_point(6);

        let mut world = World::new();
        seed_apply_resources(&mut world);
        let mut state = super::ObjectState::default();

        // A temporary attachment as a simulator sends one: worn on a point, and
        // naming *itself* as the item it came from because there is no item.
        let mut object = bare_object(pcode::PRIMITIVE);
        object.full_id = ObjectKey::from(own);
        object.parent_id = RegionLocalObjectId(9);
        object.state = attached_to_right_hand;
        object.name_value = format!("AttachItemID STRING RW SV {own}");
        let scoped = object.scoped_id();
        apply_one(&mut world, &mut state, &object)?;
        assert_eq!(
            state
                .objects()
                .get(&scoped)
                .and_then(|it| it.attachment_item),
            Some(own),
            "the ingest must keep the item id the wire named"
        );
        assert!(is_temp_attachment(&state, ObjectKey::from(own)));

        // The same object again with no name-values at all: the last known item
        // id stands, because losing it would silently un-refuse the speaker.
        let mut nameless = object.clone();
        nameless.name_value = String::new();
        apply_one(&mut world, &mut state, &nameless)?;
        assert_eq!(
            state
                .objects()
                .get(&scoped)
                .and_then(|it| it.attachment_item),
            Some(own),
            "an update carrying no name-values must not blank the item id"
        );

        // Detached: no attachment point, so no attachment item either.
        let mut detached = object.clone();
        detached.state = 0;
        detached.parent_id = RegionLocalObjectId(0);
        apply_one(&mut world, &mut state, &detached)?;
        assert_eq!(
            state
                .objects()
                .get(&scoped)
                .and_then(|it| it.attachment_item),
            None,
            "an object that is no longer an attachment has no attachment item"
        );
        assert!(!is_temp_attachment(&state, ObjectKey::from(own)));
        Ok(())
    }

    /// The attachment point a worn prim is on is its own when it is the
    /// attachment root, and its root's when it is a linked child — which is
    /// how a mesh head's submeshes, parented to the wearer's body rather than
    /// to the point, find out they are on the Skull. An unworn linkset has no
    /// point anywhere in it.
    #[test]
    fn a_linked_child_is_worn_on_its_roots_attachment_point() {
        use bevy::prelude::World;
        use sl_client_bevy::ObjectKey;

        use sl_viewer_world_api::ObjectState;

        let mut world = World::new();
        let mut objects = ObjectState::default();
        let mut track = |local: u32, point: Option<u8>, parent: Option<u32>| {
            let mut object = bare_object(pcode::PRIMITIVE);
            object.full_id = ObjectKey::from(Uuid::from_u128(u128::from(local)));
            object.local_id = RegionLocalObjectId(local);
            let scoped = object.scoped_id();
            let entity = world.spawn_empty().id();
            let geometry = world.spawn_empty().id();
            let mut tracked = tracked_stub(&object, entity, geometry);
            tracked.attachment_point = point;
            if let Some(parent) = parent {
                let mut root = object.clone();
                root.local_id = RegionLocalObjectId(parent);
                tracked.parent = root.scoped_id();
                tracked.is_root = false;
            }
            objects.insert_tracked(scoped, tracked);
            scoped
        };
        // A worn root (on the Skull, parented to an avatar that is not
        // tracked here) with a linked child; an unworn root with a child.
        let worn_root = track(1, Some(2), None);
        let worn_child = track(2, None, Some(1));
        let loose_root = track(3, None, None);
        let loose_child = track(4, None, Some(3));
        let untracked = {
            let mut object = bare_object(pcode::PRIMITIVE);
            object.local_id = RegionLocalObjectId(99);
            object.scoped_id()
        };

        assert_eq!(objects.attachment_point_of(worn_root), Some(2));
        assert_eq!(objects.attachment_point_of(worn_child), Some(2));
        assert_eq!(objects.attachment_point_of(loose_root), None);
        assert_eq!(objects.attachment_point_of(loose_child), None);
        assert_eq!(objects.attachment_point_of(untracked), None);
    }

    /// The RLV admission test's one exclusion, read off the tracked objects
    /// this module fills: a *temporary* attachment (one whose `AttachItemID` is
    /// its own id) speaking while `RLVaEnableTemporaryAttachments` is off.
    ///
    /// The or-chain's shape is what is under test, not the flag: every other
    /// speaker — a worn collar, a rezzed prim, an object that has not been
    /// streamed at all — must stay admitted whatever that flag says, because
    /// inverting this would refuse every ordinary RLV device there is.
    #[test]
    fn only_a_refused_temp_attachment_falls_out_of_the_owner_say_gate() {
        use bevy::prelude::World;
        use sl_client_bevy::{ChatSource, ChatType, ObjectKey};
        use sl_settings::{Scope, SettingValue, SettingsStore};
        use sl_viewer_settings::ViewerSettings;

        use sl_viewer_world_api::ObjectState;
        use sl_viewer_world_api::rlv::{
            SETTING_ENABLE_TEMP_ATTACH, SETTING_MAIN, is_temp_attachment, register_settings,
            swallows_owner_say,
        };

        let temp = Uuid::from_u128(0x7e_11_a2);
        let worn = Uuid::from_u128(0xc0_11a2);
        let item = Uuid::from_u128(0x1_7e_11);
        let unstreamed = Uuid::from_u128(0xdead);

        let mut world = World::new();
        let mut objects = ObjectState::default();
        for (index, (full_id, attachment_item)) in [(temp, Some(temp)), (worn, Some(item))]
            .into_iter()
            .enumerate()
        {
            let mut object = bare_object(pcode::PRIMITIVE);
            object.full_id = ObjectKey::from(full_id);
            object.local_id = RegionLocalObjectId(u32::try_from(index).unwrap_or(0) + 1);
            let entity = world.spawn_empty().id();
            let geometry = world.spawn_empty().id();
            let mut tracked = tracked_stub(&object, entity, geometry);
            tracked.attachment_point = Some(6);
            tracked.attachment_item = attachment_item;
            objects.insert_tracked(object.scoped_id(), tracked);
        }

        assert!(is_temp_attachment(&objects, ObjectKey::from(temp)));
        assert!(!is_temp_attachment(&objects, ObjectKey::from(worn)));
        assert!(!is_temp_attachment(&objects, ObjectKey::from(unstreamed)));

        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        settings.set(Scope::Global, SETTING_MAIN, SettingValue::Bool(true));
        let admits = |settings: &ViewerSettings, speaker: Uuid| {
            swallows_owner_say(
                Some(settings),
                Some(&objects),
                ChatSource::Object(ObjectKey::from(speaker)),
                ChatType::Owner,
                "@detach=n",
            )
        };

        // The roster's default is on, which is the reference's default too: a
        // temp attachment is obeyed like anything else.
        for speaker in [temp, worn, unstreamed] {
            assert!(admits(&settings, speaker), "{speaker} must be admitted");
        }

        // Turned off, and exactly one speaker drops out.
        settings.set(
            Scope::Global,
            SETTING_ENABLE_TEMP_ATTACH,
            SettingValue::Bool(false),
        );
        assert!(
            !admits(&settings, temp),
            "a refused temp attachment must not be obeyed"
        );
        for speaker in [worn, unstreamed] {
            assert!(
                admits(&settings, speaker),
                "{speaker} is not a temp attachment and must stay admitted"
            );
        }

        // A speaker that is not an object at all cannot be a temp attachment,
        // so the exclusion never reaches it — the reference's `(!chatter)`
        // first clause, which admits and leaves the refusal to the intake.
        assert!(swallows_owner_say(
            Some(&settings),
            Some(&objects),
            ChatSource::Agent(AgentKey::from(Uuid::from_u128(5))),
            ChatType::Owner,
            "@detach=n",
        ));
    }

    /// The terse-update fast path's gate: a motion-only update (the merged
    /// snapshot moves, but every per-block component input is identical)
    /// reports unchanged — while a flipped block input (floating text, update
    /// flags / physics toggle, material byte, linkset identity) trips it.
    #[test]
    fn non_motion_gate_ignores_motion_and_tracks_block_inputs() {
        use bevy::prelude::World;

        let object = bare_object(pcode::PRIMITIVE);
        let scoped = object.scoped_id();
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let geometry = world.spawn_empty().id();
        let tracked = tracked_stub(&object, entity, geometry);

        // A pure motion change: position and velocity move, nothing else.
        let mut moved = object.clone();
        moved.motion.position.x += 5.0;
        moved.motion.velocity.z = 1.5;
        assert!(
            !tracked.non_motion_blocks_changed(&moved, true, scoped, None),
            "a motion-only update must take the fast path"
        );

        // Floating text set by a script.
        let mut texted = object.clone();
        texted.text = "hello".to_owned();
        assert!(tracked.non_motion_blocks_changed(&texted, true, scoped, None));

        // An update-flags change (e.g. the physics toggle).
        let mut flagged = object.clone();
        flagged.update_flags |= 1;
        assert!(tracked.non_motion_blocks_changed(&flagged, true, scoped, None));

        // A material-byte change.
        let mut rematerialed = object.clone();
        rematerialed.material = rematerialed.material.wrapping_add(1);
        assert!(tracked.non_motion_blocks_changed(&rematerialed, true, scoped, None));

        // A linkset-identity change (unlink/relink).
        assert!(tracked.non_motion_blocks_changed(&object, false, scoped, None));
    }

    /// The build floater echoes an edit into the tracked object at once, so
    /// the simulator's echo of it brings blocks equal to the tracked ones: it
    /// must still refresh the scene's components, or a light retuned, a probe
    /// made a mirror or a prim made physical would show in the panel and
    /// nowhere else.
    #[test]
    fn a_local_echo_does_not_hide_the_simulators_echo() {
        use bevy::prelude::World;
        use sl_viewer_world_api::ObjectState;

        let object = bare_object(pcode::PRIMITIVE);
        let scoped = object.scoped_id();
        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let geometry = world.spawn_empty().id();
        let mut state = ObjectState::default();
        let _replaced = state.insert_tracked(scoped, tracked_stub(&object, entity, geometry));

        let mut lit = object.clone();
        lit.extra.light = Some(sl_client_bevy::LightData {
            color: [255, 128, 0, 255],
            radius: 5.0,
            cutoff: 0.0,
            falloff: 0.75,
        });
        state.apply_local_extra_edit(&scoped, lit.extra.clone());
        let echoed = state
            .tracked_mut(&scoped)
            .is_some_and(|tracked| tracked.non_motion_blocks_changed(&lit, true, scoped, None));
        assert!(echoed, "the simulator's echo of a local edit refreshes");

        for edit in [
            |state: &mut ObjectState, scoped| state.apply_local_flag_edit(&scoped, 1, true),
            |state: &mut ObjectState, scoped| state.apply_local_material_edit(&scoped, 3),
        ] {
            if let Some(mut tracked) = state.tracked_mut(&scoped) {
                tracked.local_echo = false;
            }
            edit(&mut state, scoped);
            let echoed = state.tracked_mut(&scoped).is_some_and(|tracked| {
                tracked.local_echo && tracked.non_motion_blocks_changed(&lit, true, scoped, None)
            });
            assert!(echoed, "a flag or material echo refreshes too");
        }
    }

    /// The agent-relative permission bits ride the **linkset root**, so a child
    /// prim — the selection "Edit linked parts" makes — must read its root's
    /// modify grant, not its own (empty) flags. This is what every build-tool
    /// gate reads through `ObjectState::agent_can_modify`; a gate that read the
    /// child's own `update_flags` instead greyed a perfectly editable prim.
    #[test]
    fn agent_flags_fold_in_the_linkset_root() {
        use bevy::prelude::{Entity, World};

        use sl_viewer_world_api::FLAGS_OBJECT_MODIFY;

        let mut world = World::new();
        let mut state = super::ObjectState::default();

        // A two-prim linkset: the root carries the modify bit the simulator
        // computed for this agent, the child carries none of its own.
        let mut root_object = bare_object(pcode::PRIMITIVE);
        root_object.update_flags = FLAGS_OBJECT_MODIFY;
        let root_scoped = root_object.scoped_id();
        let mut root = tracked_stub(
            &root_object,
            world.spawn_empty().id(),
            world.spawn_empty().id(),
        );
        root.parent = root_scoped;
        root.is_root = true;

        let mut child_object = bare_object(pcode::PRIMITIVE);
        child_object.local_id = RegionLocalObjectId(2);
        child_object.parent_id = RegionLocalObjectId(1);
        child_object.update_flags = 0;
        let child_scoped = child_object.scoped_id();
        let mut child = tracked_stub(
            &child_object,
            world.spawn_empty().id(),
            world.spawn_empty().id(),
        );
        child.parent = root_scoped;
        child.is_root = false;

        state.insert_tracked(root_scoped, root);
        state.insert_tracked(child_scoped, child);

        assert_eq!(
            state.agent_flags(&child_scoped),
            Some(FLAGS_OBJECT_MODIFY),
            "a child prim's agent flags OR in its root's"
        );
        assert!(
            state.agent_can_modify(&child_scoped),
            "a child prim of a modifiable linkset is modifiable"
        );

        // A no-modify linkset stays no-modify: the walk grants nothing on its own.
        let mut locked_object = bare_object(pcode::PRIMITIVE);
        locked_object.local_id = RegionLocalObjectId(3);
        locked_object.update_flags = 0;
        let locked_scoped = locked_object.scoped_id();
        let mut locked = tracked_stub(&locked_object, Entity::PLACEHOLDER, Entity::PLACEHOLDER);
        locked.parent = locked_scoped;
        state.insert_tracked(locked_scoped, locked);
        assert!(
            !state.agent_can_modify(&locked_scoped),
            "a tracked object with no modify bit anywhere in its linkset is not modifiable"
        );
    }

    /// The stale-entity guard drops a tracked object whose entity Bevy's recursive
    /// despawn has already taken with its parent — the linkset-child / worn-attachment
    /// race behind the `bevy_ecs::error::handler` "Entity despawned" warning. The
    /// entry must be gone so a later update respawns the object cleanly instead of
    /// queuing an insert on a dead (later generation-mismatched) entity.
    #[test]
    fn stale_guard_drops_a_hierarchy_despawned_tracked_object() {
        use bevy::prelude::{ChildOf, World};

        let mut world = World::new();
        // A linkset: a root, its child, and the child's geometry holder. Bevy's
        // recursive despawn takes the child (and holder) with the root, exactly how an
        // objects.rs entity dies without our own `remove_object` cleaning the map.
        let root = world.spawn_empty().id();
        let child = world.spawn(ChildOf(root)).id();
        let geometry = world.spawn(ChildOf(child)).id();

        let object = bare_object(pcode::PRIMITIVE);
        let scoped = object.scoped_id();
        let mut state = super::ObjectState::default();
        let _absent = state.insert_tracked(scoped, tracked_stub(&object, child, geometry));

        world.entity_mut(root).despawn();
        assert!(
            world.get_entity(child).is_err(),
            "the child dies with its root — the premise of the race"
        );

        let dropped = state.drop_stale_tracked_entity(scoped, |e| world.get_entity(e).is_ok());
        assert_eq!(dropped, Some(child), "the stale entry is reported dropped");
        assert!(
            state.objects().is_empty(),
            "the stale entry is gone so a later update respawns the object"
        );
    }

    /// The guard leaves a live tracked object untouched: it must never drop an object
    /// still on screen, or a real live transform / material write would be lost (the
    /// warning's fix must not become a rendering bug of its own).
    #[test]
    fn stale_guard_keeps_a_live_tracked_object() {
        use bevy::prelude::World;

        let mut world = World::new();
        let entity = world.spawn_empty().id();
        let geometry = world.spawn_empty().id();

        let object = bare_object(pcode::PRIMITIVE);
        let scoped = object.scoped_id();
        let mut state = super::ObjectState::default();
        let _absent = state.insert_tracked(scoped, tracked_stub(&object, entity, geometry));

        let dropped = state.drop_stale_tracked_entity(scoped, |e| world.get_entity(e).is_ok());
        assert_eq!(dropped, None, "a live entity is not dropped");
        assert!(
            state.objects().contains_key(&scoped),
            "the live object is retained"
        );
    }

    /// End-to-end guard on the real `apply_object`(super::apply_object) path: a
    /// linkset child whose entity was despawned out from under the map (Bevy's
    /// recursive despawn taking it with a parent, without our `remove_object`) is
    /// **respawned** on its next update — a fresh, live entity re-parented to its
    /// still-live root — rather than queuing an insert on the dead entity (the
    /// `bevy_ecs::error::handler` "Entity despawned" warning this task fixes).
    #[test]
    fn apply_object_respawns_a_child_despawned_out_from_under_the_map()
    -> Result<(), Box<dyn core::error::Error>> {
        use bevy::prelude::{ChildOf, World};

        let mut world = World::new();
        seed_apply_resources(&mut world);

        let mut state = super::ObjectState::default();
        let root_obj = bare_object(pcode::PRIMITIVE);
        let mut child_obj = bare_object(pcode::PRIMITIVE);
        child_obj.local_id = RegionLocalObjectId(2);
        // A linkset child: its parent is the root prim (local id 1).
        child_obj.parent_id = RegionLocalObjectId(1);
        let root_scoped = root_obj.scoped_id();
        let child_scoped = child_obj.scoped_id();

        // Spawn the root then the child; the child parents to the root's entity.
        apply_one(&mut world, &mut state, &root_obj)?;
        apply_one(&mut world, &mut state, &child_obj)?;
        let root_entity = state
            .objects()
            .get(&root_scoped)
            .ok_or("root tracked")?
            .entity;
        let child_entity = state
            .objects()
            .get(&child_scoped)
            .ok_or("child tracked")?
            .entity;
        assert!(world.get_entity(child_entity).is_ok(), "child spawned live");

        // Kill just the child entity — standing in for the hierarchy despawn that
        // takes a child / attachment with its parent (a linkset root or an avatar's
        // joint node) with no `remove_object` to clean the map. The stale entry stays.
        world.entity_mut(child_entity).despawn();
        assert!(
            world.get_entity(child_entity).is_err(),
            "the child entity is now dead"
        );
        assert!(
            state.objects().contains_key(&child_scoped),
            "but the map still tracks it (no remove_object ran) — the stale entry"
        );

        // A later ObjectUpdated for the child: the guard drops the stale entry and the
        // spawn path re-creates the object, re-parented to the still-live root.
        apply_one(&mut world, &mut state, &child_obj)?;
        let new_child = state
            .objects()
            .get(&child_scoped)
            .ok_or("child re-tracked")?
            .entity;
        assert_ne!(new_child, child_entity, "respawned as a fresh entity");
        assert!(
            world.get_entity(new_child).is_ok(),
            "the respawned child entity is live"
        );
        assert_eq!(
            world.get::<ChildOf>(new_child).map(ChildOf::parent),
            Some(root_entity),
            "the respawned child re-parents to its still-live root"
        );
        Ok(())
    }

    /// Every path that drops a tracked object drops its deferred builds with it —
    /// without any of them saying so.
    ///
    /// While the build queues lived *inside* `TrackedObject`, removing the object
    /// from the map dropped them implicitly; a side table keyed by scoped id made
    /// every removal path responsible for saying `forget`, and nothing failed to
    /// compile when one did not. As a component on the object entity they are
    /// implicit again. This pins all three ways an object leaves the scene — a
    /// `KillObject`-style removal (which takes the linkset's children too), the
    /// stale-entity guard, and the world-reset purge — against a leak that would
    /// otherwise keep a plain prim's retained texture entry alive for every object
    /// the session has ever seen.
    #[test]
    fn every_removal_path_drops_the_deferred_builds() -> Result<(), Box<dyn core::error::Error>> {
        use crate::material_cache::MaterialCache;
        use crate::meshes::MeshManager;
        use crate::textures::{PrimTextures, TextureManager};
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{Assets, Commands, Mesh, World};
        use sl_viewer_kit::face_material::FaceMaterial;
        use sl_viewer_kit::geometry_cache::GeometryCache;
        use sl_viewer_world_api::DecodedTextures;

        /// The resources `apply_object`(super::apply_object) takes, as one
        /// `SystemState` tuple (named to satisfy `type_complexity`).
        type ApplyParams<'w, 's> = (super::FaceIds<'w, 's>, super::GeometryStores<'w, 's>);

        /// How many object entities still carry outstanding deferred build work.
        fn queued(world: &mut World) -> usize {
            world.query::<&super::ObjectBuilds>().iter(world).count()
        }

        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<DecodedTextures>();
        world.init_resource::<PrimTextures>();
        world.init_resource::<MeshManager>();
        world.init_resource::<GeometryCache>();
        world.init_resource::<MaterialCache>();

        let root_obj = bare_object(pcode::PRIMITIVE);
        let mut child_obj = bare_object(pcode::PRIMITIVE);
        child_obj.local_id = RegionLocalObjectId(2);
        child_obj.parent_id = RegionLocalObjectId(1);
        let root_scoped = root_obj.scoped_id();

        let apply = |world: &mut World,
                     state: &mut super::ObjectState,
                     object: &Object|
         -> Result<(), Box<dyn core::error::Error>> {
            let mut params: SystemState<ApplyParams> = SystemState::new(world);
            let (faces, mut stores) = params
                .get_mut(world)
                .map_err(|error| format!("system params: {error}"))?;
            super::apply_object(state, object, &faces, &mut stores.build());
            params.apply(world);
            Ok(())
        };

        // A two-prim linkset. Both are plain prims, so each keeps its
        // re-tessellation inputs — exactly the two of them are queued.
        let mut state = super::ObjectState::default();
        apply(&mut world, &mut state, &root_obj)?;
        apply(&mut world, &mut state, &child_obj)?;
        assert_eq!(
            queued(&mut world),
            2,
            "both plain prims queued their re-tessellation inputs"
        );

        // 1. The `KillObject` / derender removal: the root takes its linkset
        //    child's builds with it, because it despawns both entities.
        let mut removals: SystemState<Commands> = SystemState::new(&mut world);
        let mut commands = removals
            .get_mut(&mut world)
            .map_err(|error| format!("system params: {error}"))?;
        let removed = state.remove_object(root_scoped, &mut commands);
        removals.apply(&mut world);
        assert_eq!(removed.len(), 2, "the removal reports the child as well");
        assert_eq!(
            queued(&mut world),
            0,
            "removing the linkset drops both prims' deferred builds"
        );

        // 2. The stale-entity guard: an object whose entity a parent's hierarchy
        //    despawn already took leaves no build record behind either.
        let mut state = super::ObjectState::default();
        apply(&mut world, &mut state, &root_obj)?;
        let entity = state
            .objects()
            .get(&root_scoped)
            .ok_or("root tracked")?
            .entity;
        world.entity_mut(entity).despawn();
        let dropped = state.drop_stale_tracked_entity(root_scoped, |e| world.get_entity(e).is_ok());
        assert_eq!(dropped, Some(entity), "the stale entry is dropped");
        assert_eq!(
            queued(&mut world),
            0,
            "the stale entry's deferred builds went with its entity"
        );

        // 3. The world-reset purge: every record goes, like every entity.
        let mut state = super::ObjectState::default();
        apply(&mut world, &mut state, &root_obj)?;
        apply(&mut world, &mut state, &child_obj)?;
        let mut purge: SystemState<Commands> = SystemState::new(&mut world);
        let mut commands = purge
            .get_mut(&mut world)
            .map_err(|error| format!("system params: {error}"))?;
        state.purge(&mut commands);
        purge.apply(&mut world);
        assert_eq!(
            queued(&mut world),
            0,
            "a world reset drops the deferred builds with the object mirror"
        );
        Ok(())
    }

    /// **A rebuild keeps the entity that drew each face**
    /// ([[viewer-prim-rebuild-drops-a-click]],
    /// [[viewer-object-face-entity-respawn-churn]]).
    ///
    /// A re-tessellation used to despawn every face entity and spawn replacements,
    /// which threw away everything other systems had attached to *that face* — most
    /// visibly its pick tag, since `assign_object_face_pick_tags` only reaches a
    /// face a frame after it spawns. The frame a prim re-meshed therefore had no
    /// pickable geometry at all and swallowed whatever click landed on it.
    ///
    /// Two halves, on the real `apply_object`(super::apply_object) path:
    ///
    /// 1. a texture edit (the commonest rebuild there is) re-tessellates the prim
    ///    and hands every face back its own entity, marker components and all;
    /// 2. the rebuilt face still reports as **changed**, which is what the four
    ///    one-shot registrars key on now that a rebuild no longer *adds* the
    ///    `PrimFaceEntity` marker — were that not so, a re-tessellated face would
    ///    keep its old PBR / bump / legacy-material registration and render from
    ///    the material handle of geometry it no longer draws;
    /// 3. a rebuild that produces *fewer* faces (here a prim turning into a tree,
    ///    six faces down to one) keeps face 0's entity and despawns the rest.
    #[test]
    fn a_rebuild_reuses_each_face_entity() -> Result<(), Box<dyn core::error::Error>> {
        use crate::material_cache::MaterialCache;
        use crate::meshes::MeshManager;
        use crate::textures::{PrimTextures, TextureManager};
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{Assets, Changed, Component, Entity, Mesh, Query, World};
        use sl_viewer_kit::face_material::FaceMaterial;
        use sl_viewer_kit::geometry_cache::GeometryCache;
        use sl_viewer_world_api::DecodedTextures;

        /// Stands in for the per-face state a rebuild used to throw away — a pick
        /// tag, a registry slot, a collider — attached by "another system" and
        /// expected to survive.
        #[derive(Component)]
        struct Pinned;

        /// The resources `apply_object`(super::apply_object) takes, as one
        /// `SystemState` tuple (named to satisfy `type_complexity`).
        type ApplyParams<'w, 's> = (super::FaceIds<'w, 's>, super::GeometryStores<'w, 's>);

        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<DecodedTextures>();
        world.init_resource::<PrimTextures>();
        world.init_resource::<MeshManager>();
        world.init_resource::<GeometryCache>();
        world.init_resource::<MaterialCache>();

        let apply = |world: &mut World,
                     state: &mut super::ObjectState,
                     object: &Object|
         -> Result<(), Box<dyn core::error::Error>> {
            let mut params: SystemState<ApplyParams> = SystemState::new(world);
            let (faces, mut stores) = params
                .get_mut(world)
                .map_err(|error| format!("system params: {error}"))?;
            super::apply_object(state, object, &faces, &mut stores.build());
            params.apply(world);
            Ok(())
        };

        // The object's face entities, sorted so two builds compare as sets.
        let faces_of = |state: &super::ObjectState, scoped: super::ScopedObjectId| -> Vec<Entity> {
            let mut faces = state
                .objects()
                .get(&scoped)
                .map(|tracked| tracked.face_entities.clone())
                .unwrap_or_default();
            faces.sort_unstable();
            faces
        };

        let mut state = super::ObjectState::default();
        let object = bare_object(pcode::PRIMITIVE);
        let scoped = object.scoped_id();
        apply(&mut world, &mut state, &object)?;

        let built = faces_of(&state, scoped);
        assert!(
            !built.is_empty(),
            "the fixture prim must tessellate some faces for this test to mean anything"
        );
        for &face in &built {
            world.entity_mut(face).insert(Pinned);
        }

        // What the registrars see: the faces whose `PrimFaceEntity` was written
        // since this query last ran. Drained once here so the initial build's
        // writes are behind it and the next read is the rebuild's alone.
        let mut written: SystemState<Query<Entity, Changed<super::PrimFaceEntity>>> =
            SystemState::new(&mut world);
        let _initial: Vec<Entity> = written
            .get(&world)
            .map_err(|error| format!("system params: {error}"))?
            .iter()
            .collect();

        // 1. A texture edit: same shape, a new `TextureEntry`, so the faces and
        //    their materials are rebuilt — on the very same entities.
        let mut retextured = object.clone();
        retextured.texture_entry = vec![0_u8; 16];
        apply(&mut world, &mut state, &retextured)?;
        assert_eq!(
            faces_of(&state, scoped),
            built,
            "a re-tessellation must hand each face back the entity that drew it, \
             not spawn replacements"
        );
        for &face in &built {
            assert!(
                world.get::<Pinned>(face).is_some(),
                "and everything another system attached to {face} must survive it — \
                 a fresh entity would carry no pick tag, and the click that frame is lost"
            );
        }

        // 2. And they read as changed, so the PBR / bump / legacy-material
        //    registrars re-register them against their new material handles.
        let mut rewritten: Vec<Entity> = written
            .get(&world)
            .map_err(|error| format!("system params: {error}"))?
            .iter()
            .collect();
        rewritten.sort_unstable();
        assert_eq!(
            rewritten, built,
            "a rebuilt face must report as changed — it is no longer *added*, so a \
             registrar keyed on `Added` would never see the new material"
        );

        // 3. Fewer faces than before: the tree's one face keeps the prim's face-0
        //    entity, and the five the geometry no longer has are despawned.
        let mut tree = retextured.clone();
        tree.pcode = pcode::TREE;
        apply(&mut world, &mut state, &tree)?;
        let regrown = faces_of(&state, scoped);
        assert_eq!(regrown.len(), 1, "a tree renders one face, got {regrown:?}");
        let kept = regrown.first().copied().ok_or("the tree built no face")?;
        assert!(
            built.contains(&kept),
            "and it is one of the prim's own face entities, not a fresh one"
        );
        for &face in &built {
            assert_eq!(
                world.get_entity(face).is_ok(),
                regrown.contains(&face),
                "face {face} must be alive exactly if the new geometry claimed it"
            );
        }
        Ok(())
    }

    /// The reference's alpha-pool gate ([`is_fully_transparent`](super::is_fully_transparent)):
    /// only a tint alpha of exactly zero with no glow culls the face.
    ///
    /// Each case is one clause of `alpha > 0.f || te->getGlow() > 0.f`: an
    /// opaque tint and the faintest non-zero alpha both draw; the glow term
    /// keeps an invisible face that carries SL's glow; and it is the **tint**
    /// alpha, so a face made invisible by its texture is unaffected (its
    /// texture id does not enter the decision at all).
    #[test]
    fn only_a_zero_tint_alpha_without_glow_culls_a_face() {
        let face = |alpha: u8, glow: f32| {
            let mut face = TextureFace::new(TextureKey::from(Uuid::from_u128(3)));
            face.color = [255, 255, 255, alpha];
            face.glow = glow;
            face
        };
        assert!(super::is_fully_transparent(&face(0, 0.0)));
        assert!(!super::is_fully_transparent(&face(1, 0.0)));
        assert!(!super::is_fully_transparent(&face(255, 0.0)));
        assert!(!super::is_fully_transparent(&face(0, 0.25)));
    }

    /// A fully transparent face is built **hidden**, so it is in no draw batch
    /// at all — neither the blend pass nor the shadow pass, which is what the
    /// reference achieves by never adding it to a batch. A re-texture that
    /// makes the same face opaque again shows it, on the very entity the
    /// rebuild reused ([`a_rebuild_reuses_each_face_entity`]).
    ///
    /// The regression: an invisible root prim — the box an animesh linkset or a
    /// vehicle is commonly built around — contributed nothing to the colour
    /// buffer but still cast a solid shadow over everything it enclosed.
    #[test]
    fn a_fully_transparent_face_is_built_hidden() -> Result<(), Box<dyn core::error::Error>> {
        use crate::material_cache::MaterialCache;
        use crate::meshes::MeshManager;
        use crate::textures::{PrimTextures, TextureManager};
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{Assets, Mesh, Visibility, World};
        use sl_client_bevy::{TextureEntry, encode_texture_entry};
        use sl_viewer_kit::face_material::FaceMaterial;
        use sl_viewer_kit::geometry_cache::GeometryCache;
        use sl_viewer_world_api::DecodedTextures;

        /// The resources `apply_object`(super::apply_object) takes, as one
        /// `SystemState` tuple (named to satisfy `type_complexity`).
        type ApplyParams<'w, 's> = (super::FaceIds<'w, 's>, super::GeometryStores<'w, 's>);

        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<DecodedTextures>();
        world.init_resource::<PrimTextures>();
        world.init_resource::<MeshManager>();
        world.init_resource::<GeometryCache>();
        world.init_resource::<MaterialCache>();

        let apply = |world: &mut World,
                     state: &mut super::ObjectState,
                     object: &Object|
         -> Result<(), Box<dyn core::error::Error>> {
            let mut params: SystemState<ApplyParams> = SystemState::new(world);
            let (faces, mut stores) = params
                .get_mut(world)
                .map_err(|error| format!("system params: {error}"))?;
            super::apply_object(state, object, &faces, &mut stores.build());
            params.apply(world);
            Ok(())
        };

        // A prim whose whole texture entry is one face at `alpha` — the wire
        // encoding applies a single face's value to every face as the default.
        let tinted = |alpha: u8| {
            let mut object = bare_object(pcode::PRIMITIVE);
            let mut face = TextureFace::new(TextureKey::from(Uuid::from_u128(11)));
            face.color = [255, 255, 255, alpha];
            object.texture_entry = encode_texture_entry(&TextureEntry { faces: vec![face] });
            object
        };

        let mut state = super::ObjectState::default();
        let invisible = tinted(0);
        let scoped = invisible.scoped_id();
        apply(&mut world, &mut state, &invisible)?;
        let faces = state
            .objects()
            .get(&scoped)
            .map(|tracked| tracked.face_entities.clone())
            .unwrap_or_default();
        assert!(
            !faces.is_empty(),
            "the fixture prim must tessellate some faces for this test to mean anything"
        );
        for &face in &faces {
            assert_eq!(
                world.get::<Visibility>(face).copied(),
                Some(Visibility::Hidden),
                "a fully transparent face must be built hidden"
            );
            assert!(
                world.get::<super::TransparencyCulled>(face).is_some(),
                "and marked, which is what keeps it clickable in build mode"
            );
        }

        // The same object re-textured opaque: every face is shown again.
        apply(&mut world, &mut state, &tinted(255))?;
        for &face in &faces {
            assert_eq!(
                world.get::<Visibility>(face).copied(),
                Some(Visibility::Inherited),
                "an opaque re-texture must show the face its rebuild reused"
            );
            assert!(
                world.get::<super::TransparencyCulled>(face).is_none(),
                "and clear the mark, so the pick admits it only while it is hidden"
            );
        }
        Ok(())
    }

    /// A rigged mesh standing in the world goes to the static mesh path and
    /// back again, keeping its build inputs both ways.
    ///
    /// `build_rigged_in_world` turns the skinned bind's pending build into a
    /// static one the mesh path will build (flagged, so it is not deferred
    /// straight back), `scoped_in_world_rigged` lists it whether it is still
    /// queued or already built, and `rebind_in_world_rigged` parks it on the
    /// bind again with the flag cleared. A plain static mesh is none of this.
    #[test]
    fn an_in_world_rigged_mesh_round_trips_through_the_static_path()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{
            ObjectBuilds, PendingBuilds, PendingGeometry, PendingMesh, PendingRiggedMesh,
            SceneObject,
        };
        use crate::material_cache::MaterialInternContext;
        use bevy::ecs::system::SystemState;
        use bevy::prelude::World;
        use sl_client_bevy::{CircuitId, Priority, ScopedObjectId};

        let key = MeshKey::from(Uuid::from_u128(0x5c14));
        let object = bare_object(pcode::PRIMITIVE);
        let mesh = |in_world_rig: bool| PendingMesh {
            key,
            texture_entry: vec![7_u8; 4],
            scale: [1.0, 2.0, 3.0],
            priority: Priority::IDLE,
            intern: MaterialInternContext::for_object(&object, false, false),
            in_world_rig,
        };
        let scoped = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(10));
        let plain_scoped = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(11));
        let mut world = World::new();
        let entity = world
            .spawn((
                SceneObject {
                    scoped_id: scoped,
                    category: ObjectCategory::Mesh,
                },
                ObjectBuilds {
                    pending: Some(PendingGeometry::RiggedMesh(PendingRiggedMesh {
                        mesh: mesh(false),
                    })),
                    ..ObjectBuilds::default()
                },
            ))
            .id();
        let plain = world
            .spawn((
                SceneObject {
                    scoped_id: plain_scoped,
                    category: ObjectCategory::Mesh,
                },
                ObjectBuilds {
                    mesh_rebuild: Some(mesh(false)),
                    ..ObjectBuilds::default()
                },
            ))
            .id();

        let mut params: SystemState<PendingBuilds> = SystemState::new(&mut world);
        let mut builds = params.get_mut(&mut world)?;
        assert!(builds.scoped_in_world_rigged().is_empty());
        assert_eq!(builds.build_rigged_in_world(entity), Some(key));
        assert_eq!(
            builds.build_rigged_in_world(entity),
            None,
            "a build already handed back is not handed back twice"
        );
        match builds.pending(entity) {
            Some(PendingGeometry::Mesh(pending)) => {
                assert!(
                    pending.in_world_rig,
                    "the static build must not defer again"
                );
                assert_eq!(pending.texture_entry, vec![7_u8; 4]);
                assert_eq!(
                    pending.scale.map(f32::to_bits),
                    [1.0_f32, 2.0, 3.0].map(f32::to_bits)
                );
            }
            other => return Err(format!("expected a static mesh build, got {other:?}").into()),
        }
        assert_eq!(builds.scoped_in_world_rigged(), vec![(scoped, entity)]);

        // Worn or animated while still queued: back on the bind, unflagged.
        assert!(builds.rebind_in_world_rigged(entity));
        match builds.pending(entity) {
            Some(PendingGeometry::RiggedMesh(pending)) => {
                assert_eq!(pending.key(), key);
                assert!(!pending.mesh.in_world_rig);
            }
            other => return Err(format!("expected a skinned bind, got {other:?}").into()),
        }
        assert!(builds.scoped_in_world_rigged().is_empty());

        // Built static (`apply_object_meshes` took the pending build and kept its
        // inputs as the LOD rebuild record), then bound: the same.
        let _handed_back = builds.build_rigged_in_world(entity);
        let Some(PendingGeometry::Mesh(built)) = builds.take_pending(entity) else {
            return Err("the handed-back build is a static one".into());
        };
        builds.set_mesh_rebuild(entity, built);
        assert_eq!(builds.scoped_in_world_rigged(), vec![(scoped, entity)]);
        assert!(builds.rebind_in_world_rigged(entity));
        assert!(matches!(
            builds.pending(entity),
            Some(PendingGeometry::RiggedMesh(_))
        ));
        assert!(
            builds
                .get(entity)
                .is_some_and(|record| record.mesh_rebuild.is_none()),
            "the static rebuild record goes with the static build"
        );

        // An ordinary static mesh is not an in-world rigged one.
        assert!(!builds.rebind_in_world_rigged(plain));
        assert_eq!(builds.build_rigged_in_world(plain), None);
        Ok(())
    }

    /// A rigged mesh bound skinned keeps its build inputs and the skeleton it
    /// was bound to, so it can be built again when its linkset changes:
    /// `finish_skinned_build` files them, `scoped_skinned` lists them,
    /// `build_skinned_in_world` hands them to the static mesh path and
    /// `rebind_skinned` parks them on the skinned bind again. A static mesh
    /// is none of this.
    #[test]
    fn a_skinned_rigged_mesh_keeps_what_it_needs_to_build_again()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{
            ObjectBuilds, PendingBuilds, PendingGeometry, PendingMesh, PendingRiggedMesh,
            SceneObject,
        };
        use crate::material_cache::MaterialInternContext;
        use bevy::ecs::system::SystemState;
        use bevy::prelude::World;
        use sl_client_bevy::{CircuitId, ObjectKey, Priority, ScopedObjectId};
        use sl_viewer_world_api::PoseSlotKey;

        let key = MeshKey::from(Uuid::from_u128(0x5c15));
        let object = bare_object(pcode::PRIMITIVE);
        let mesh = || PendingMesh {
            key,
            texture_entry: vec![9_u8; 4],
            scale: [1.0, 2.0, 3.0],
            priority: Priority::IDLE,
            intern: MaterialInternContext::for_object(&object, false, false),
            in_world_rig: false,
        };
        let slot = PoseSlotKey::Animesh(ObjectKey::from(Uuid::from_u128(0xa1)));
        let scoped = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(10));
        let plain_scoped = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(11));
        let mut world = World::new();
        let entity = world
            .spawn((
                SceneObject {
                    scoped_id: scoped,
                    category: ObjectCategory::Mesh,
                },
                ObjectBuilds {
                    pending: Some(PendingGeometry::RiggedMesh(PendingRiggedMesh {
                        mesh: mesh(),
                    })),
                    ..ObjectBuilds::default()
                },
            ))
            .id();
        let plain = world
            .spawn((
                SceneObject {
                    scoped_id: plain_scoped,
                    category: ObjectCategory::Mesh,
                },
                ObjectBuilds {
                    pending: Some(PendingGeometry::Mesh(mesh())),
                    ..ObjectBuilds::default()
                },
            ))
            .id();

        let mut params: SystemState<PendingBuilds> = SystemState::new(&mut world);
        let mut builds = params.get_mut(&mut world)?;
        assert!(builds.scoped_skinned().is_empty());
        assert!(
            !builds.finish_skinned_build(plain, slot),
            "a static build is not a skinned one"
        );
        assert!(builds.finish_skinned_build(entity, slot));
        assert!(builds.pending(entity).is_none(), "the build is done");
        assert!(
            builds.get(entity).is_some_and(|record| !record.is_empty()),
            "the record stays for the inputs it keeps"
        );
        assert_eq!(builds.scoped_skinned(), vec![(scoped, entity, slot)]);

        // Linked into another animated object: back on the bind.
        assert!(builds.rebind_skinned(entity));
        match builds.pending(entity) {
            Some(PendingGeometry::RiggedMesh(pending)) => {
                assert_eq!(pending.key(), key);
                assert_eq!(pending.texture_entry(), [9_u8; 4].as_slice());
            }
            other => return Err(format!("expected a skinned bind, got {other:?}").into()),
        }
        assert!(builds.scoped_skinned().is_empty());
        assert!(!builds.rebind_skinned(entity), "nothing is bound to rebind");

        // Bound again, then unlinked into the world: a static build, flagged
        // so the mesh path does not defer it straight back.
        assert!(builds.finish_skinned_build(entity, slot));
        assert_eq!(builds.build_skinned_in_world(entity), Some(key));
        match builds.pending(entity) {
            Some(PendingGeometry::Mesh(pending)) => assert!(pending.in_world_rig),
            other => return Err(format!("expected a static mesh build, got {other:?}").into()),
        }
        assert!(builds.scoped_skinned().is_empty());
        assert_eq!(builds.scoped_in_world_rigged(), vec![(scoped, entity)]);
        assert_eq!(builds.build_skinned_in_world(entity), None);
        assert_eq!(builds.build_skinned_in_world(plain), None);
        Ok(())
    }
}
