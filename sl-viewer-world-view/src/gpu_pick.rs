//! **GPU ID-buffer picking** (`roadmap/context/gpu-avatars.md` §6, Phase 3):
//! the cursor pick is a render, not a ray cast.
//!
//! A tiny offscreen **pick view** — the main camera's frustum cropped by
//! projection to a `CROP_SIZE`² logical-pixel square around the cursor —
//! renders every pick-tagged mesh under the cursor into an `Rgba32Uint` ID
//! target (tag, fragment depth bits, submission sequence) over a
//! `Depth32Float` depth test, with **two shader variants**: static meshes by
//! their `GlobalTransform`, skinned meshes through the very
//! `SkinUniforms.current_buffer` palettes the visible pass consumes (GPU-posed
//! avatars are therefore picked **exactly where they are drawn**, morphs and
//! physics included — the fix for the Phase 1b rest-pose pick regression).
//! [`bevy::render::gpu_readback::Readback`] lifts the ID target back 1–2
//! frames later; the centre texel resolves through the `PickRegistry` to an
//! avatar / object face / terrain / water, and the depth unprojects through
//! the **submitting frame's** matrices (kept per in-flight pick) to the world
//! hit point.
//!
//! Pick identity rides [`MeshTag`] — `class:4 | generation:8 | index:20`
//! (`encode_pick_tag`) — assigned at spawn by the `assign_*` systems (avatar
//! submeshes via [`AvatarPickTarget`], prim faces via [`PrimFaceEntity`],
//! terrain patches, water planes) and freed on despawn. Name tags keep their
//! own `MeshTag` meaning (the billboard atlas channel) and are never drawn
//! into the ID target: each submission takes the [`NameTagHitTest`] rect test
//! at its cursor instead, and the resolve answers with whichever is nearer,
//! the drawn hit or the tagged avatar — the reference's world pick tests every
//! avatar's tag beside the world (`LLPipeline::lineSegmentIntersectInWorld`),
//! so every consumer below sees a click on a tag as a click on its avatar.
//! HUD attachments are excluded from the pick view by their HUD
//! [`RenderLayers`] and keep the [`crate::hud_pick`] orthographic test.
//!
//! Consumers ([`GpuPicker::request`] → [`GpuPickResolved`]): the hover
//! tooltip (dwell-gated, ~[`PICK_HZ`] Hz), the left-click touch, the
//! right-click context-menu resolver, the double-click teleport, the
//! inventory-drag world drop, the debug pick inspector, the Alt-click camera
//! focus (the one request that looks through water), and the automation
//! layer's aim probes ([`PickProbes`]). Non-cursor ray
//! casts (edit-tool axis rays, camera collision, the arm-reach probe, the
//! crosshair `P` diagnostic) deliberately stay on `MeshRayCast`.
//!
//! The render-world half (pipelines, prepare, the pass) lives in
//! `render`; this module is the main-world registry, queue and resolve.
//! `collect_pick_warm_set` extracts every currently pickable mesh layout
//! each frame (not only while a pick is active) so
//! `render::warm_gpu_pick_pipelines` can start compiling both pipeline
//! variants as avatars/prims rez — the first real pick then finds them
//! ready instead of missing while compilation catches up.

pub(crate) mod render;

use std::collections::{HashMap, HashSet};

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::camera::primitives::Aabb;
use bevy::camera::primitives::Frustum;
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::math::Affine3A;
use bevy::mesh::MeshTag;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::TextureUsages;
use bevy::render::texture::GpuImage;
use bevy::window::PrimaryWindow;

use sl_client_bevy::{AgentKey, PrimFaceId, ScopedObjectId};

use sl_viewer_intents::{DragPickActive, DragPickHit, DragWorldPick};
use sl_viewer_world_api::{
    AvatarPickTarget, PickProbes, ProbeHit, ProbeTarget, TerrainSurface, ViewerCamera, WorldPhase,
    on_hud_layer,
};
use sl_viewer_world_objects::name_tag_billboard::NameTagHitTest;
use sl_viewer_world_objects::objects::{PrimFaceEntity, SceneObject, WornPickTarget};
use sl_viewer_world_scene::water::WaterCell;

/// The internal handle `pick.wesl` is loaded under.
const PICK_SHADER_HANDLE: Handle<Shader> = uuid_handle!("3f5d1a82-6c47-49b3-8e90-b21f7c04a6de");

/// The pick view's square crop, in logical pixels per side (and texels per
/// side of the ID target). The centre texel is the cursor pixel; the margin
/// exists so the projection crop collapses frustum culling to the handful of
/// entities around the cursor.
pub(crate) const CROP_SIZE: u32 = 9;

/// `CROP_SIZE` as the f32 the crop matrix uses.
const CROP_PIXELS: f32 = 9.0;

/// The centre texel index of the crop (both axes).
const CROP_CENTRE: u32 = 4;

/// Bytes per `Rgba32Uint` texel of the ID target.
const ID_TEXEL_BYTES: usize = 16;

/// The repeat-pick cadence continuous consumers (hover, drag, the inspector)
/// request at, in Hz.
pub const PICK_HZ: f32 = 15.0;

/// Frames after which an unanswered in-flight pick is delivered as a miss and
/// dropped (readbacks normally answer within 2–3 frames; this only fires when
/// the render side never ran, e.g. a still-compiling pipeline at startup).
const PICK_TIMEOUT_FRAMES: u32 = 120;

/// The most in-flight picks kept; the oldest is delivered as a miss beyond
/// this (requests arrive at most once per frame, readbacks answer in 2–3).
const PICK_PENDING_CAP: usize = 8;

/// The most candidate draws one pick submission carries (a safety bound for
/// the extract copy; a 9-px crop never legitimately covers more).
const PICK_ITEM_CAP: usize = 512;

/// Conservative world half-extent (metres) of a skinned avatar part's pick
/// bound. Skinned parts have no CPU `Aabb` (their drawn bounds live in the GPU
/// palettes), so the cursor-crop cull bounds them by a fixed box around the
/// avatar origin — large enough to cover any pose's reach and a worn mesh
/// body, small enough to drop avatars that are not near the cursor. Without
/// it every skinned part in the region was an unconditional candidate, so a
/// crowd filled [`PICK_ITEM_CAP`] with off-cursor parts and the one actually
/// under the cursor was dropped (the pick missed it).
const SKINNED_PICK_BOUND: f32 = 3.0;

/// Where a pick tag's class bits start: `class:4 | generation:8 | index:20`.
const PICK_CLASS_SHIFT: u32 = 28;

/// Where a pick tag's generation bits start.
///
/// A freed slot index is recycled, and a read-back tag is resolved two to three
/// frames after it was captured — so without a generation the click meant for a
/// derendered object could be answered by whatever took its slot in the
/// meantime ([[viewer-audit-gpu-pick-slot-lifecycle]]). The slot table bumps
/// this counter every time an index is freed, and [`PickRegistry::resolve`]
/// refuses a tag whose generation is no longer the index's.
const PICK_GENERATION_SHIFT: u32 = 20;

/// The mask over a pick tag's generation bits, once shifted down. Eight bits:
/// a stale tag is at most three frames old, so a false match would need its
/// slot freed and reallocated 256 times inside those three frames.
const PICK_GENERATION_MASK: u32 = 0xFF;

/// The mask over a pick tag's index bits — 20 bits, just over a million live
/// slots per class. A dense region's face entities are counted in the low
/// hundreds of thousands, and freed indices are recycled, so the tables only
/// ever grow to the peak *live* count.
const PICK_INDEX_MASK: u32 = 0x000F_FFFF;

/// The pick class of an avatar submesh (index → avatar slot).
const CLASS_AVATAR: u32 = 1;

/// The pick class of an object face (index → object-face slot).
const CLASS_OBJECT_FACE: u32 = 2;

/// The pick class of a terrain patch (no per-entity slot; the depth carries
/// the information).
const CLASS_TERRAIN: u32 = 3;

/// The pick class of a water plane (occludes, resolves to `Water`).
const CLASS_WATER: u32 = 4;

/// Encode a pick tag from its class, the slot's generation and its index
/// (`class:4 | generation:8 | index:20`). `None` when either outgrows its
/// field.
fn encode_pick_tag(class: u32, generation: u32, index: u32) -> Option<u32> {
    (index <= PICK_INDEX_MASK && generation <= PICK_GENERATION_MASK).then(|| {
        class.wrapping_shl(PICK_CLASS_SHIFT)
            | generation.wrapping_shl(PICK_GENERATION_SHIFT)
            | index
    })
}

/// The generation an index carries after being freed once more — wrapping
/// inside the tag's eight generation bits rather than growing out of them.
const fn next_generation(generation: u32) -> u32 {
    generation.wrapping_add(1) & PICK_GENERATION_MASK
}

/// Split a pick tag back into `(class, generation, index)`.
const fn decode_pick_tag(tag: u32) -> (u32, u32, u32) {
    (
        tag.wrapping_shr(PICK_CLASS_SHIFT),
        tag.wrapping_shr(PICK_GENERATION_SHIFT) & PICK_GENERATION_MASK,
        tag & PICK_INDEX_MASK,
    )
}

/// Whether a pick tag is a water plane's.
const fn is_water_tag(tag: u32) -> bool {
    let (class, _generation, _index) = decode_pick_tag(tag);
    class == CLASS_WATER
}

/// What a resolved pick tag names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickResolution {
    /// An avatar's geometry — the base body, a rigid part, the placeholder
    /// sphere, or (with `worn` set) a worn rigged attachment submesh.
    Avatar {
        /// The avatar the geometry belongs to.
        agent: AgentKey,
        /// The worn object of a rigged attachment submesh, so the hit can
        /// route to the attachment pies; `None` for the body itself.
        worn: Option<ScopedObjectId>,
    },
    /// A prim face of an in-world (or worn rigid) object.
    ObjectFace {
        /// The face's mesh entity (for the surface-refinement ray test).
        entity: Entity,
        /// The object the face belongs to.
        scoped: ScopedObjectId,
        /// The face's Linden face index.
        face: PrimFaceId,
    },
    /// A terrain patch (bare land; the hit point is the depth unprojection).
    Terrain,
    /// A water plane (pickable-opaque so it occludes what is under it, but no
    /// consumer targets it).
    Water,
}

/// One allocated avatar pick slot: the `(agent, worn)` identity shared —
/// reference-counted — by every submesh of that pairing.
#[derive(Debug, Clone, Copy)]
struct AvatarSlot {
    /// The avatar the slot's submeshes belong to.
    agent: AgentKey,
    /// The worn object of a rigged attachment submesh set, `None` for the
    /// body's own parts.
    worn: Option<ScopedObjectId>,
    /// How many live entities carry this slot's tag.
    refs: u32,
}

/// One allocated object-face pick slot (one per face entity).
#[derive(Debug, Clone, Copy)]
struct ObjectFaceSlot {
    /// The face's mesh entity.
    entity: Entity,
    /// The object the face belongs to.
    scoped: ScopedObjectId,
    /// The face's Linden face index.
    face: PrimFaceId,
}

/// One entry of a slot table: what the index names while it is allocated, and
/// the generation every tag naming this index carries.
///
/// The generation is what makes a recycled index safe. A read-back tag is
/// resolved two to three frames after the GPU captured it; the slot it names
/// can have been freed and handed to a different object in between, and
/// without the counter the click would be answered by the new occupant
/// ([[viewer-audit-gpu-pick-slot-lifecycle]]).
#[derive(Debug, Clone, Copy)]
struct SlotEntry<T> {
    /// Bumped each time this index is freed, so every tag issued before the
    /// free stops matching. Wraps within [`PICK_GENERATION_MASK`].
    generation: u32,
    /// The identity this index names, or `None` while it sits on the free list.
    slot: Option<T>,
}

impl<T> SlotEntry<T> {
    /// A freshly allocated entry at generation zero — an index that has never
    /// been recycled.
    const fn first(slot: T) -> Self {
        Self {
            generation: 0,
            slot: Some(slot),
        }
    }
}

/// The pick-ID registry: dense free-listed slot tables per class, the
/// entity → tag map used to free on despawn, and the tag → identity resolve
/// the readback goes through.
#[derive(Resource, Debug, Default)]
pub(crate) struct PickRegistry {
    /// Avatar slots by index (class 1).
    avatar_slots: Vec<SlotEntry<AvatarSlot>>,
    /// Free avatar slot indices.
    avatar_free: Vec<u32>,
    /// The live `(agent, worn)` → avatar slot index map (slots are shared).
    avatar_index: HashMap<(AgentKey, Option<ScopedObjectId>), u32>,
    /// Object-face slots by index (class 2).
    object_slots: Vec<SlotEntry<ObjectFaceSlot>>,
    /// Free object-face slot indices.
    object_free: Vec<u32>,
    /// Every tagged entity's tag, for freeing on removal/despawn.
    entity_tags: HashMap<Entity, u32>,
}

impl PickRegistry {
    /// Allocate (or share) the avatar slot for `(agent, worn)` and record
    /// `entity` under its tag. `None` only on 28-bit slot exhaustion.
    fn alloc_avatar(
        &mut self,
        entity: Entity,
        agent: AgentKey,
        worn: Option<ScopedObjectId>,
    ) -> Option<u32> {
        let index = match self.avatar_index.get(&(agent, worn)) {
            Some(index) => {
                let index = *index;
                if let Some(entry) = self.avatar_slots.get_mut(usize::try_from(index).ok()?)
                    && let Some(slot) = entry.slot.as_mut()
                {
                    slot.refs = slot.refs.saturating_add(1);
                }
                index
            }
            None => {
                let slot = AvatarSlot {
                    agent,
                    worn,
                    refs: 1,
                };
                let index = match self.avatar_free.pop() {
                    Some(free) => {
                        // A recycled index keeps its generation, which the free
                        // that returned it here already bumped.
                        let entry = self.avatar_slots.get_mut(usize::try_from(free).ok()?)?;
                        entry.slot = Some(slot);
                        free
                    }
                    None => {
                        let index = u32::try_from(self.avatar_slots.len()).ok()?;
                        self.avatar_slots.push(SlotEntry::first(slot));
                        index
                    }
                };
                self.avatar_index.insert((agent, worn), index);
                index
            }
        };
        let generation = self
            .avatar_slots
            .get(usize::try_from(index).ok()?)?
            .generation;
        let tag = encode_pick_tag(CLASS_AVATAR, generation, index)?;
        self.entity_tags.insert(entity, tag);
        Some(tag)
    }

    /// Allocate the object-face slot for `entity` and record it under its
    /// tag. `None` only on 28-bit slot exhaustion.
    fn alloc_object_face(
        &mut self,
        entity: Entity,
        scoped: ScopedObjectId,
        face: PrimFaceId,
    ) -> Option<u32> {
        let slot = ObjectFaceSlot {
            entity,
            scoped,
            face,
        };
        let index = match self.object_free.pop() {
            Some(free) => {
                // A recycled index keeps its generation, which the free that
                // returned it here already bumped — so the tag issued below
                // differs from the one the previous occupant held.
                let entry = self.object_slots.get_mut(usize::try_from(free).ok()?)?;
                entry.slot = Some(slot);
                free
            }
            None => {
                let index = u32::try_from(self.object_slots.len()).ok()?;
                self.object_slots.push(SlotEntry::first(slot));
                index
            }
        };
        let generation = self
            .object_slots
            .get(usize::try_from(index).ok()?)?
            .generation;
        let tag = encode_pick_tag(CLASS_OBJECT_FACE, generation, index)?;
        self.entity_tags.insert(entity, tag);
        Some(tag)
    }

    /// Record `entity` under a fixed-class tag (terrain / water — no slot).
    fn note_fixed(&mut self, entity: Entity, tag: u32) {
        self.entity_tags.insert(entity, tag);
    }

    /// Allocate whatever `pending` names and record its entity's tag — the one
    /// entry point [`queue_pick_tags`] uses, so every class is allocated under
    /// the same liveness rule.
    fn alloc(&mut self, pending: PendingPickTag) -> Option<u32> {
        match pending {
            PendingPickTag::Avatar {
                entity,
                agent,
                worn,
            } => self.alloc_avatar(entity, agent, worn),
            PendingPickTag::ObjectFace {
                entity,
                scoped,
                face,
            } => self.alloc_object_face(entity, scoped, face),
            PendingPickTag::Fixed { entity, tag } => {
                self.note_fixed(entity, tag);
                Some(tag)
            }
        }
    }

    /// Free whatever `entity` held: drop an avatar slot reference (freeing
    /// the slot at zero), free an object-face slot, or forget a fixed tag.
    ///
    /// A tag whose generation is no longer the index's names a slot that has
    /// already been freed and handed on, so it frees nothing — the entry
    /// belongs to somebody else now.
    fn free_entity(&mut self, entity: Entity) {
        let Some(tag) = self.entity_tags.remove(&entity) else {
            return;
        };
        let (class, generation, index) = decode_pick_tag(tag);
        let Ok(slot_index) = usize::try_from(index) else {
            return;
        };
        match class {
            CLASS_AVATAR => {
                if let Some(entry) = self.avatar_slots.get_mut(slot_index)
                    && entry.generation == generation
                {
                    let emptied = match entry.slot.as_mut() {
                        Some(slot) => {
                            slot.refs = slot.refs.saturating_sub(1);
                            slot.refs == 0
                        }
                        None => false,
                    };
                    if emptied {
                        if let Some(slot) = entry.slot.take() {
                            self.avatar_index.remove(&(slot.agent, slot.worn));
                        }
                        entry.generation = next_generation(entry.generation);
                        self.avatar_free.push(index);
                    }
                }
            }
            CLASS_OBJECT_FACE => {
                if let Some(entry) = self.object_slots.get_mut(slot_index)
                    && entry.generation == generation
                    && entry.slot.take().is_some()
                {
                    entry.generation = next_generation(entry.generation);
                    self.object_free.push(index);
                }
            }
            _fixed => {}
        }
    }

    /// Resolve a read-back tag to what it names (`None` for 0, a freed or
    /// unknown slot, or a **stale** one — an index recycled since the tag was
    /// captured, which the generation catches).
    pub(crate) fn resolve(&self, tag: u32) -> Option<PickResolution> {
        if tag == 0 {
            return None;
        }
        let (class, generation, index) = decode_pick_tag(tag);
        match class {
            CLASS_AVATAR => {
                let entry = self.avatar_slots.get(usize::try_from(index).ok()?)?;
                let slot = (entry.generation == generation)
                    .then_some(entry.slot.as_ref())
                    .flatten()?;
                Some(PickResolution::Avatar {
                    agent: slot.agent,
                    worn: slot.worn,
                })
            }
            CLASS_OBJECT_FACE => {
                let entry = self.object_slots.get(usize::try_from(index).ok()?)?;
                let slot = (entry.generation == generation)
                    .then_some(entry.slot.as_ref())
                    .flatten()?;
                Some(PickResolution::ObjectFace {
                    entity: slot.entity,
                    scoped: slot.scoped,
                    face: slot.face,
                })
            }
            CLASS_TERRAIN => Some(PickResolution::Terrain),
            CLASS_WATER => Some(PickResolution::Water),
            _unknown => None,
        }
    }

    /// Resolve what a tagged entity names — the CPU resolver's path, which has
    /// the hit entity in hand instead of a read-back tag.
    pub(crate) fn resolve_entity(&self, entity: Entity) -> Option<PickResolution> {
        self.entity_tags
            .get(&entity)
            .copied()
            .and_then(|tag| self.resolve(tag))
    }
}

/// The encoded pick tag on a pickable mesh entity — the assignment systems'
/// marker (its value also rides the sibling [`MeshTag`]). Entities without it
/// are invisible to the pick view.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PickId(pub(crate) u32);

// ---------------------------------------------------------------------------
// Tag assignment / freeing.
// ---------------------------------------------------------------------------

/// One entity an assignment system decided to tag, carried to the deferred
/// command that allocates its slot (see [`queue_pick_tags`]).
#[derive(Debug, Clone, Copy)]
enum PendingPickTag {
    /// An avatar submesh, taking the `(agent, worn)` slot its siblings share.
    Avatar {
        /// The submesh to tag.
        entity: Entity,
        /// The avatar the geometry belongs to.
        agent: AgentKey,
        /// The worn object of a rigged attachment submesh, `None` for the body.
        worn: Option<ScopedObjectId>,
    },
    /// A prim face, taking a slot of its own.
    ObjectFace {
        /// The face entity to tag.
        entity: Entity,
        /// The object the face belongs to.
        scoped: ScopedObjectId,
        /// The face's Linden face index.
        face: PrimFaceId,
    },
    /// Terrain or water: a fixed class tag with no slot to allocate.
    Fixed {
        /// The patch or plane to tag.
        entity: Entity,
        /// The class tag it carries.
        tag: u32,
    },
}

impl PendingPickTag {
    /// The entity this tag is for.
    const fn entity(&self) -> Entity {
        match *self {
            Self::Avatar { entity, .. }
            | Self::ObjectFace { entity, .. }
            | Self::Fixed { entity, .. } => entity,
        }
    }
}

/// Allocate every pending tag and insert it, as one deferred command.
///
/// Allocating in the system and inserting through `Commands` used to be two
/// steps with a gap in between: an entity despawned in that gap never received
/// its [`PickId`], so no `RemovedComponents<PickId>` ever fired for it and both
/// its slot and its `entity_tags` entry leaked for the life of the session
/// ([[viewer-audit-gpu-pick-slot-lifecycle]]). The code knew the insert could be
/// lost — that is what its `try_insert` was for — but the registry had already
/// been written by then.
///
/// Doing both inside one exclusive command closes it. The allocation is
/// unwound with the ordinary [`PickRegistry::free_entity`] path if the entity
/// turns out to be gone, so there is no second liveness rule to keep in step
/// with the first; its replacement is tagged when it appears, as before.
fn queue_pick_tags(commands: &mut Commands, pending: Vec<PendingPickTag>) {
    if pending.is_empty() {
        return;
    }
    commands.queue(move |world: &mut World| {
        let scoped = world.try_resource_scope(|world, mut registry: Mut<PickRegistry>| {
            for item in pending {
                let entity = item.entity();
                let Some(tag) = registry.alloc(item) else {
                    warn!("gpu-pick: slot space exhausted; entity stays unpickable");
                    continue;
                };
                match world.get_entity_mut(entity) {
                    Ok(mut tagged) => {
                        tagged.insert((PickId(tag), MeshTag::new(tag)));
                    }
                    // Despawned since the query ran (a region purge, an object
                    // removed by an earlier event this frame): give the slot
                    // straight back rather than leaving it held by a dead id.
                    Err(_despawned) => registry.free_entity(entity),
                }
            }
        });
        if scoped.is_none() {
            warn!("gpu-pick: no pick registry to tag into; entities stay unpickable");
        }
    });
}

/// Tag every untagged avatar mesh piece (base body parts, rigid parts, the
/// placeholder sphere, worn rigged submeshes) with its avatar's class-1 tag —
/// worn rigged submeshes get their own `(agent, worn)` slot so a hit on them
/// routes to the attachment pies.
#[expect(
    clippy::type_complexity,
    reason = "a query's term list is its type; splitting it loses the single-query guarantee"
)]
pub(crate) fn assign_avatar_pick_tags(
    untagged: Query<
        (Entity, &AvatarPickTarget, Option<&WornPickTarget>),
        (With<Mesh3d>, Without<PickId>),
    >,
    mut commands: Commands,
) {
    let pending = untagged
        .iter()
        .map(|(entity, target, worn)| PendingPickTag::Avatar {
            entity,
            agent: target.agent(),
            worn: worn.map(|worn| worn.scoped),
        })
        .collect();
    queue_pick_tags(&mut commands, pending);
}

/// Tag every untagged prim-face mesh with its object's class-2 tag, resolved
/// by walking up to the owning [`SceneObject`]. Faces whose object is not yet
/// in the hierarchy retry next frame (the `Without<PickId>` filter keeps the
/// retry set empty at steady state). Avatar-tagged submeshes are excluded —
/// the class-1 rule owns them.
#[expect(
    clippy::type_complexity,
    reason = "a query's term list is its type; splitting it loses the single-query guarantee"
)]
pub(crate) fn assign_object_face_pick_tags(
    untagged: Query<
        (Entity, &PrimFaceEntity),
        (With<Mesh3d>, Without<PickId>, Without<AvatarPickTarget>),
    >,
    scene: Query<&SceneObject>,
    parents: Query<&ChildOf>,
    mut commands: Commands,
) {
    let mut pending = Vec::new();
    for (entity, face) in &untagged {
        // Walk up the linkset to the entity carrying the scene identity (the
        // same walk the resolvers use).
        let mut current = entity;
        let scoped = loop {
            if let Ok(scene) = scene.get(current) {
                break Some(scene.scoped_id);
            }
            match parents.get(current) {
                Ok(child_of) => current = child_of.parent(),
                Err(_root) => break None,
            }
        };
        let Some(scoped) = scoped else {
            continue;
        };
        pending.push(PendingPickTag::ObjectFace {
            entity,
            scoped,
            face: face.face_id,
        });
    }
    queue_pick_tags(&mut commands, pending);
}

/// Tag every untagged terrain patch with the shared class-3 tag (the depth
/// unprojection carries the actual ground point).
#[expect(
    clippy::type_complexity,
    reason = "a query's term list is its type; splitting it loses the single-query guarantee"
)]
pub(crate) fn assign_terrain_pick_tags(
    untagged: Query<Entity, (With<TerrainSurface>, With<Mesh3d>, Without<PickId>)>,
    mut commands: Commands,
) {
    let Some(tag) = encode_pick_tag(CLASS_TERRAIN, 0, 0) else {
        return;
    };
    let pending = untagged
        .iter()
        .map(|entity| PendingPickTag::Fixed { entity, tag })
        .collect();
    queue_pick_tags(&mut commands, pending);
}

/// Tag every untagged water plane (endless ocean + per-region planes) with
/// the shared class-4 tag, so water occludes what is under it without being a
/// pick target itself.
#[expect(
    clippy::type_complexity,
    reason = "a query's term list is its type; splitting it loses the single-query guarantee"
)]
pub(crate) fn assign_water_pick_tags(
    untagged: Query<Entity, (With<WaterCell>, With<Mesh3d>, Without<PickId>)>,
    mut commands: Commands,
) {
    let Some(tag) = encode_pick_tag(CLASS_WATER, 0, 0) else {
        return;
    };
    let pending = untagged
        .iter()
        .map(|entity| PendingPickTag::Fixed { entity, tag })
        .collect();
    queue_pick_tags(&mut commands, pending);
}

/// Free the registry slot of every entity whose [`PickId`] went away
/// (despawn, or an explicit removal).
pub(crate) fn free_pick_tags(
    mut registry: ResMut<PickRegistry>,
    mut removed: RemovedComponents<PickId>,
) {
    for entity in removed.read() {
        registry.free_entity(entity);
    }
}

/// Emit each pick-tagged mesh into [`GpuPickWarmSet`] **once, when it rezzes**,
/// so the render world can kick off its pick-pipeline compilation the moment the
/// mesh becomes pickable — during world-rez / login — instead of only on the
/// first pick over it (`render::warm_gpu_pick_pipelines`).
///
/// **Change-driven, not a per-frame rescan.** The query is filtered to entities
/// that just became pickable ([`Added<PickId>`]) or whose mesh handle just
/// changed ([`Changed<Mesh3d>`], e.g. a placeholder swapped for the decoded
/// mesh); in steady state it matches nothing, so this costs ~0. It used to scan
/// **every** `With<PickId>` entity every frame — ~3.6 ms/frame on a dense region
/// (every tessellated prim face is pick-tagged), rebuilding a near-constant set
/// ([[viewer-perf-pick-warm-set-scales-with-crowd]]). The render world keys the
/// actual pipeline by mesh layout and retries a not-yet-uploaded mesh until it
/// lands (see `render::warm_gpu_pick_pipelines`), so warming stays tied to
/// **rez** — a mesh is warm well before any pick reaches it, never lazily on the
/// first pick.
#[expect(
    clippy::type_complexity,
    reason = "an ECS system's arguments are its injected queries; the change-detection filter is inherently a nested tuple"
)]
pub(crate) fn collect_pick_warm_set(
    mut warm: ResMut<GpuPickWarmSet>,
    candidates: Query<
        (&Mesh3d, Has<SkinnedMesh>),
        (With<PickId>, Or<(Added<PickId>, Changed<Mesh3d>)>),
    >,
) {
    // Only this frame's newly-pickable / re-meshed entities. The render world
    // folds these into its persistent retry set, so nothing is dropped by
    // clearing here (a mesh not yet uploaded is retried render-side).
    warm.0.clear();
    let mut seen = HashSet::new();
    for (mesh3d, skinned) in &candidates {
        let mesh_id = mesh3d.0.id();
        if seen.insert((skinned, mesh_id)) {
            warm.0.push((skinned, mesh_id));
        }
    }
}

// ---------------------------------------------------------------------------
// The request / pending / resolve plumbing.
// ---------------------------------------------------------------------------

/// Why a pick was requested — carried through to [`GpuPickResolved`] so each
/// consumer reads only its own answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPurpose {
    /// The hover tooltip's dwell pick.
    Hover,
    /// The media-face hover (`hover_media_faces`): which media-on-prim face, if
    /// any, is the nearest thing under the cursor — so an avatar / wall in front
    /// of a media screen suppresses its controls, occlusion-correct and without a
    /// whole-scene `MeshRayCast`.
    Media,
    /// The left-click world touch.
    Touch,
    /// The right-click context-menu resolver.
    RightClick,
    /// The double-click teleport.
    DoubleClick,
    /// The inventory drag's world drop target.
    Drag,
    /// The `SL_VIEWER_DEBUG_PICK` cursor inspector.
    Inspector,
    /// A [`PickProbes`] question — "what would a click here hit?" — at a point
    /// that need not be the cursor.
    Probe,
    /// The Alt-click camera focus, which looks through water.
    Focus {
        /// Which Alt-click asked, so that the answer to an earlier one is not
        /// taken for the answer to the latest.
        click: u32,
    },
}

impl PickPurpose {
    /// Whether this pick looks through water to what is under it. Water covers
    /// everything below sea level, and what it hides is never drawn into the
    /// ID target, so such a pick has to leave the water out of the draw:
    /// discarding a [`PickResolution::Water`] answer would find nothing.
    const fn ignores_water(self) -> bool {
        match self {
            Self::Focus { click: _ } => true,
            Self::Hover
            | Self::Media
            | Self::Touch
            | Self::RightClick
            | Self::DoubleClick
            | Self::Drag
            | Self::Inspector
            | Self::Probe => false,
        }
    }
}

/// A resolved pick, delivered 1–2 frames after its request.
#[derive(Message, Debug, Clone)]
pub struct GpuPickResolved {
    /// The purpose the request carried.
    pub purpose: PickPurpose,
    /// The cursor position the pick was taken at, logical pixels.
    pub cursor: Vec2,
    /// The world ray through the cursor at request time (for surface
    /// refinement and look-at derivation).
    pub ray: Ray3d,
    /// What the centre pixel showed, or `None` for a miss (sky, or an
    /// untagged mesh).
    pub hit: Option<GpuPickHit>,
}

/// The hit half of a [`GpuPickResolved`].
#[derive(Debug, Clone, Copy)]
pub struct GpuPickHit {
    /// What the pick tag resolved to.
    pub resolution: PickResolution,
    /// The world-space hit point (the centre pixel's depth unprojected
    /// through the submitting frame's matrices).
    pub world_point: Vec3,
    /// The distance from the ray origin to the hit point, metres.
    pub distance: f32,
}

/// One in-flight pick: the submission identity and everything the resolve
/// needs from the submitting frame.
#[derive(Debug, Clone)]
struct PendingPick {
    /// The sequence number rendered into the ID target.
    sequence: u32,
    /// The cursor position at request time.
    cursor: Vec2,
    /// The world ray through the cursor at request time.
    ray: Ray3d,
    /// The inverse of the submitting frame's cropped `clip_from_world`, for
    /// the depth unprojection.
    world_from_clip: Mat4,
    /// The purposes riding this submission.
    purposes: Vec<PickPurpose>,
    /// The name tag the cursor was over at submission, as a hit on its avatar
    /// ([`name_tag_hit`]), to be weighed against what the ID target shows.
    tag: Option<GpuPickHit>,
    /// Frames since submission (for the timeout).
    age: u32,
}

/// The requests one submission answers: all at one point, and all agreeing on
/// whether water is drawn.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PickBatch {
    /// The point they ask about, logical pixels.
    cursor: Vec2,
    /// Whether water is left out of the draw ([`PickPurpose::ignores_water`]).
    ignores_water: bool,
    /// What each of them is for.
    purposes: Vec<PickPurpose>,
}

/// The main-world pick queue: consumers [`request`](GpuPicker::request) picks
/// during `Update`; `submit_gpu_picks` folds each frame's requests into one
/// submission; the readback observer resolves them.
#[derive(Resource, Debug, Default)]
pub struct GpuPicker {
    /// This frame's requests (cursor, purpose).
    requests: Vec<(Vec2, PickPurpose)>,
    /// Picks awaiting their readback.
    pending: Vec<PendingPick>,
    /// The last submission sequence number issued.
    sequence: u32,
    /// Whether the [`Readback`] component is currently installed on the
    /// readback entity.
    readback_installed: bool,
}

impl GpuPicker {
    /// Queue a pick at `cursor` (logical pixels) for `purpose`. A frame's
    /// requests at one point share a single submission, unless only some of
    /// them look through water; a request that cannot share it waits for a
    /// later frame (see `take_requests`).
    pub fn request(&mut self, cursor: Vec2, purpose: PickPurpose) {
        self.requests.push((cursor, purpose));
    }

    /// Whether a request for `purpose` is still waiting to be submitted.
    fn has_queued(&self, purpose: PickPurpose) -> bool {
        self.requests.iter().any(|(_at, queued)| *queued == purpose)
    }

    /// Take the requests one submission answers — the resolver's side of
    /// [`request`](Self::request), shared by the GPU submission and the CPU
    /// resolver so exactly one of them answers the queue.
    ///
    /// A submission renders one pixel of one set of meshes, so it takes the
    /// oldest request and every other one at the same point that agrees with it
    /// about water; the rest stay queued for the next frame. Nearly every
    /// cursor consumer asks at the live cursor with the water drawn, so they
    /// share. A [`PickPurpose::Probe`] asks about an arbitrary point, and
    /// answering it with the cursor's pixel (or the cursor's consumers with the
    /// probe's) would put a hit where nobody pointed. A [`PickPurpose::Focus`]
    /// looks through the water, and sharing its draw would let a touch or a
    /// right click reach what the water covers, or stop the focus at the water.
    pub(crate) fn take_requests(&mut self) -> Option<PickBatch> {
        let (cursor, first) = self.requests.first().copied()?;
        let ignores_water = first.ignores_water();
        let (taken, deferred): (Vec<_>, Vec<_>) = std::mem::take(&mut self.requests)
            .into_iter()
            .partition(|(at, purpose)| *at == cursor && purpose.ignores_water() == ignores_water);
        self.requests = deferred;
        Some(PickBatch {
            cursor,
            ignores_water,
            purposes: taken.into_iter().map(|(_at, purpose)| purpose).collect(),
        })
    }
}

/// The pick view's targets and readback driver, created once at startup.
#[derive(Resource, Clone)]
pub(crate) struct GpuPickTargets {
    /// The `Rgba32Uint` ID target (tag, depth bits, sequence, unused).
    pub(crate) id_image: Handle<Image>,
    /// The entity carrying the [`Readback`] component (toggled on while picks
    /// are in flight) and the readback observer.
    readback_entity: Entity,
}

impl ExtractResource<RenderApp> for GpuPickTargets {
    type Source = Self;

    /// Clone the handles into the render world.
    fn extract_resource(source: &Self) -> Self {
        source.clone()
    }
}

/// One draw of a pick submission (built in the main world, drawn in the
/// render world).
#[derive(Debug, Clone)]
pub(crate) struct GpuPickItem {
    /// The main-world entity (skin-palette offsets resolve against it).
    pub(crate) entity: Entity,
    /// The mesh asset to draw.
    pub(crate) mesh: AssetId<Mesh>,
    /// The encoded pick tag the fragment writes.
    pub(crate) tag: u32,
    /// For a static mesh its world transform; for a skinned mesh the identity
    /// (the palette supplies the world transform).
    ///
    /// Kept apart from the submission's [`GpuPickSubmission::clip_from_world`]
    /// and composed with it vertex by vertex on the GPU, world position first,
    /// as Bevy's own mesh pipeline does. Folding the two into one matrix here
    /// rounds the product differently for every entity, so the vertex two
    /// terrain patches share lands a hair apart in clip space from each of
    /// them, and a pick sampled exactly on it — an aim at a grid point on a
    /// patch seam — fell through the crack to the water behind.
    pub(crate) world_from_local: Mat4,
    /// Whether to draw through the skinned pipeline variant.
    pub(crate) skinned: bool,
}

/// The per-frame pick submission the render world draws — empty / inactive on
/// frames without requests.
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct GpuPickSubmission {
    /// The sequence rendered into the ID target this frame.
    pub(crate) sequence: u32,
    /// Whether this frame renders the pick view at all.
    pub(crate) active: bool,
    /// The cropped `clip_from_world` every draw is projected through.
    pub(crate) clip_from_world: Mat4,
    /// The candidate draws under the crop.
    pub(crate) items: Vec<GpuPickItem>,
}

impl ExtractResource<RenderApp> for GpuPickSubmission {
    type Source = Self;

    /// Clone the (tiny) submission into the render world.
    fn extract_resource(source: &Self) -> Self {
        source.clone()
    }
}

/// The distinct `(skinned, mesh)` combinations among this frame's
/// pick-tagged entities, extracted every frame regardless of whether a pick
/// is pending — the pipeline-warming counterpart of [`GpuPickSubmission`]
/// (which only carries candidates while a pick is active). Populated by
/// `collect_pick_warm_set`; consumed by
/// `render::warm_gpu_pick_pipelines`.
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct GpuPickWarmSet(Vec<(bool, AssetId<Mesh>)>);

impl ExtractResource<RenderApp> for GpuPickWarmSet {
    type Source = Self;

    /// Clone the (tiny) warm set into the render world.
    fn extract_resource(source: &Self) -> Self {
        source.clone()
    }
}

/// Build the cropped `clip_from_world`: the main camera's projection and view
/// with a clip-space crop that maps the [`CROP_PIXELS`]² square around
/// `cursor` (logical pixels, y down) onto the full NDC range — the centre
/// texel of the pick target lands exactly on the cursor pixel.
fn crop_clip_from_world(
    clip_from_view: Mat4,
    view_from_world: Mat4,
    cursor: Vec2,
    viewport: Vec2,
) -> Mat4 {
    // The cursor in NDC, and the crop's half-extent in NDC units.
    let cx = 2.0 * cursor.x / viewport.x - 1.0;
    let cy = 1.0 - 2.0 * cursor.y / viewport.y;
    let hx = CROP_PIXELS / viewport.x;
    let hy = CROP_PIXELS / viewport.y;
    // In homogeneous clip space, `ndc' = (ndc - c) / h` is linear in (x, w):
    // x' = x/h - (c/h)·w.
    let crop = Mat4::from_cols(
        Vec4::new(1.0 / hx, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / hy, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(-cx / hx, -cy / hy, 0.0, 1.0),
    );
    crop.mul_mat4(&clip_from_view.mul_mat4(&view_from_world))
}

/// The name tag under `cursor`, as a hit on the avatar it labels — the world
/// pick's tag test (`LLPipeline::lineSegmentIntersectInWorld` tests every
/// avatar's tag after the world). The tags are not drawn into the ID target,
/// so this is [`NameTagHitTest`]'s rect test, taken with the camera of the
/// submission.
fn name_tag_hit(
    tags: &NameTagHitTest,
    cursor: Vec2,
    ray: Ray3d,
    camera_transform: &GlobalTransform,
) -> Option<GpuPickHit> {
    tags.hit(cursor, ray, camera_transform.forward())
        .map(|hit| GpuPickHit {
            resolution: PickResolution::Avatar {
                agent: hit.agent,
                worn: None,
            },
            world_point: hit.point,
            distance: hit.distance,
        })
}

/// What a pick struck: the nearer of what the ID target (or the CPU ray)
/// showed and the name tag under the cursor. A tag at the same distance wins,
/// as the reference's tag test runs against the segment the world hit has
/// already shortened, end point included.
fn nearer_hit(world: Option<GpuPickHit>, tag: Option<GpuPickHit>) -> Option<GpuPickHit> {
    match (world, tag) {
        (Some(world), Some(tag)) if world.distance < tag.distance => Some(world),
        (world, None) => world,
        (_world, tag) => tag,
    }
}

/// Unproject the centre pixel's depth through the submitting frame's inverse
/// cropped `clip_from_world` (the centre texel sits at NDC (0, 0)).
fn unproject_centre(world_from_clip: &Mat4, depth: f32) -> Option<Vec3> {
    let clip = world_from_clip.mul_vec4(Vec4::new(0.0, 0.0, depth, 1.0));
    (clip.w.abs() > f32::EPSILON)
        .then(|| Vec3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w))
}

/// Parse the centre texel of a read-back ID target: `(tag, depth, sequence)`.
/// The readback buffer is row-padded to the copy alignment, so the row stride
/// is derived from the buffer length.
fn parse_centre_pixel(data: &[u8]) -> Option<(u32, f32, u32)> {
    let rows = usize::try_from(CROP_SIZE).ok()?;
    let stride = data.len().checked_div(rows)?;
    let x_offset = usize::try_from(CROP_CENTRE)
        .ok()?
        .checked_mul(ID_TEXEL_BYTES)?;
    let offset = usize::try_from(CROP_CENTRE)
        .ok()?
        .checked_mul(stride)?
        .checked_add(x_offset)?;
    let word = |at: usize| -> Option<u32> {
        let bytes = data.get(at..at.checked_add(4)?)?;
        Some(u32::from_ne_bytes(bytes.try_into().ok()?))
    };
    let tag = word(offset)?;
    let depth_bits = word(offset.checked_add(4)?)?;
    let sequence = word(offset.checked_add(8)?)?;
    Some((tag, f32::from_bits(depth_bits), sequence))
}

/// Create the ID target image and the readback entity (with its observer).
fn setup_gpu_pick_targets(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut image = Image::new_fill(
        bevy::render::render_resource::Extent3d {
            width: CROP_SIZE,
            height: CROP_SIZE,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        &[0_u8; ID_TEXEL_BYTES],
        bevy::render::render_resource::TextureFormat::Rgba32Uint,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC;
    let id_image = images.add(image);
    let readback_entity = commands
        .spawn(Name::new("gpu-pick-readback"))
        .observe(on_pick_readback)
        .id();
    commands.insert_resource(GpuPickTargets {
        id_image,
        readback_entity,
    });
}

/// Fold this frame's pick requests into one submission: compute the cropped
/// projection, walk the pick-tagged world candidates intersecting the crop
/// frustum, and stash the draw list for the render world; age and time out
/// unanswered picks; keep the [`Readback`] driver installed exactly while
/// picks are in flight.
#[expect(
    clippy::type_complexity,
    clippy::too_many_arguments,
    reason = "a query's term list is its type; splitting it loses the single-query guarantee, \
              and a Bevy system's parameters are its data access"
)]
pub(crate) fn submit_gpu_picks(
    mut picker: ResMut<GpuPicker>,
    mut submission: ResMut<GpuPickSubmission>,
    targets: Option<Res<GpuPickTargets>>,
    camera: Query<(&Camera, &GlobalTransform), With<ViewerCamera>>,
    tags: NameTagHitTest,
    candidates: Query<(
        Entity,
        &PickId,
        &Mesh3d,
        &ViewVisibility,
        &GlobalTransform,
        Option<&Aabb>,
        Has<SkinnedMesh>,
        Option<&RenderLayers>,
    )>,
    mut resolved: MessageWriter<GpuPickResolved>,
    mut commands: Commands,
) {
    // Age the in-flight picks and time out the never-answered ones.
    for pending in &mut picker.pending {
        pending.age = pending.age.saturating_add(1);
    }
    let mut timed_out = Vec::new();
    picker.pending.retain(|pending| {
        if pending.age > PICK_TIMEOUT_FRAMES {
            timed_out.push(pending.clone());
            false
        } else {
            true
        }
    });
    for pending in timed_out {
        for purpose in pending.purposes {
            resolved.write(GpuPickResolved {
                purpose,
                cursor: pending.cursor,
                ray: pending.ray,
                hit: None,
            });
        }
    }

    submission.active = false;
    submission.items.clear();

    if let Some(PickBatch {
        cursor,
        ignores_water,
        purposes,
    }) = picker.take_requests()
        && let Ok((camera, camera_transform)) = camera.single()
        && let Some(viewport) = camera.logical_viewport_size()
        && let Ok(ray) = camera.viewport_to_world(camera_transform, cursor)
    {
        let clip_from_view = camera.clip_from_view();
        let view_from_world = Mat4::from(camera_transform.affine()).inverse();
        let clip_from_world =
            crop_clip_from_world(clip_from_view, view_from_world, cursor, viewport);
        let frustum = Frustum(ViewFrustum::from_clip_from_world(&clip_from_world));

        for (entity, pick_id, mesh3d, visibility, global, aabb, skinned, layers) in &candidates {
            if !visibility.get() || on_hud_layer(layers) {
                continue;
            }
            if ignores_water && is_water_tag(pick_id.0) {
                continue;
            }
            // Cursor-crop cull. Static parts use their real Aabb; skinned parts
            // have none (their drawn bounds live in the GPU palettes), so bound
            // them conservatively by a fixed box around the avatar origin (the
            // part's `GlobalTransform` — every part is `ChildOf(root)` at the
            // avatar's world position). Culling skinned parts too is what keeps
            // a crowd from filling `PICK_ITEM_CAP` with off-cursor parts and
            // dropping the one under the cursor.
            let off_crop = if skinned {
                let bound = Aabb {
                    center: global.translation().into(),
                    half_extents: Vec3A::splat(SKINNED_PICK_BOUND),
                };
                !frustum.intersects_obb(&bound, &Affine3A::IDENTITY, true, false)
            } else if let Some(aabb) = aabb {
                !frustum.intersects_obb(aabb, &global.affine(), true, false)
            } else {
                false
            };
            if off_crop {
                continue;
            }
            if submission.items.len() >= PICK_ITEM_CAP {
                warn!("gpu-pick: candidate cap {PICK_ITEM_CAP} reached; pick may be incomplete");
                break;
            }
            let world_from_local = if skinned {
                Mat4::IDENTITY
            } else {
                Mat4::from(global.affine())
            };
            submission.items.push(GpuPickItem {
                entity,
                mesh: mesh3d.0.id(),
                tag: pick_id.0,
                world_from_local,
                skinned,
            });
        }

        picker.sequence = picker.sequence.wrapping_add(1).max(1);
        submission.sequence = picker.sequence;
        submission.active = true;
        submission.clip_from_world = clip_from_world;
        if picker.pending.len() >= PICK_PENDING_CAP {
            let dropped = picker.pending.remove(0);
            for purpose in dropped.purposes {
                resolved.write(GpuPickResolved {
                    purpose,
                    cursor: dropped.cursor,
                    ray: dropped.ray,
                    hit: None,
                });
            }
        }
        let sequence = picker.sequence;
        picker.pending.push(PendingPick {
            sequence,
            cursor,
            ray,
            world_from_clip: clip_from_world.inverse(),
            purposes,
            tag: name_tag_hit(&tags, cursor, ray, camera_transform),
            age: 0,
        });
    }

    // Keep the readback driver installed exactly while picks are in flight.
    let Some(targets) = targets else {
        return;
    };
    let want_readback = !picker.pending.is_empty();
    if want_readback && !picker.readback_installed {
        commands
            .entity(targets.readback_entity)
            .insert(Readback::texture(targets.id_image.clone()));
        picker.readback_installed = true;
    } else if !want_readback && picker.readback_installed {
        commands
            .entity(targets.readback_entity)
            .remove::<Readback>();
        picker.readback_installed = false;
    }
}

/// Whether an RLV overlay holding `@setoverlay_touch` covers `cursor`, so the
/// world pick there finds nothing (`RlvOverlayEffect::hitTest`, which the
/// reference's `LLViewerWindow::pickImmediate` asks before it hits an object
/// or the land).
fn overlay_blocks(touch: Option<&crate::rlv_overlay::RlvOverlayTouch>, cursor: Vec2) -> bool {
    touch.is_some_and(|touch| touch.blocks(cursor))
}

/// The readback observer: parse the centre texel, match its sequence to the
/// in-flight pick, resolve the tag through the registry, unproject the depth,
/// and deliver a [`GpuPickResolved`] per purpose.
fn on_pick_readback(
    readback: On<ReadbackComplete>,
    mut picker: ResMut<GpuPicker>,
    registry: Res<PickRegistry>,
    touch: Option<Res<crate::rlv_overlay::RlvOverlayTouch>>,
    mut resolved: MessageWriter<GpuPickResolved>,
) {
    let Some((tag, depth, sequence)) = parse_centre_pixel(&readback.data) else {
        return;
    };
    let Some(position) = picker
        .pending
        .iter()
        .position(|pending| pending.sequence == sequence)
    else {
        // A stale duplicate (the driver copies every frame while installed) or
        // a frame before the first submission: nothing to deliver.
        return;
    };
    let pending = picker.pending.remove(position);
    let blocked = overlay_blocks(touch.as_deref(), pending.cursor);
    let world = registry.resolve(tag).and_then(|resolution| {
        let world_point = unproject_centre(&pending.world_from_clip, depth)?;
        Some(GpuPickHit {
            resolution,
            world_point,
            distance: pending.ray.origin.distance(world_point),
        })
    });
    let hit = nearer_hit(world, pending.tag).filter(|_| !blocked);
    for purpose in pending.purposes {
        resolved.write(GpuPickResolved {
            purpose,
            cursor: pending.cursor,
            ray: pending.ray,
            hit,
        });
    }
}

/// While an inventory drag is in flight ([`DragPickActive`]), keep a
/// ~[`PICK_HZ`] Hz pick alive at the cursor so [`DragWorldPick`] stays fresh
/// for the drag's hover outline and its eventual drop; clear the stashed hit
/// when no drag is running.
///
/// The drag itself lives in the inventory panel, three tiers below this one.
/// It cannot ask for a pick directly and this crate must not know it exists, so
/// the two talk through the flag and the answer, both declared in
/// `sl-viewer-world-api`.
fn drive_drag_world_picks(
    active: Res<DragPickActive>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
    mut since_pick: Local<f32>,
    mut picker: ResMut<GpuPicker>,
    mut world_pick: ResMut<DragWorldPick>,
) {
    if !active.active {
        if world_pick.hit.is_some() {
            world_pick.hit = None;
        }
        *since_pick = f32::MAX;
        return;
    }
    let Some(cursor) = windows
        .single()
        .ok()
        .and_then(|window| window.cursor_position())
    else {
        return;
    };
    *since_pick += time.delta_secs();
    if *since_pick >= 1.0 / PICK_HZ {
        picker.request(cursor, PickPurpose::Drag);
        *since_pick = 0.0;
    }
}

/// Fold every resolved drag pick into [`DragWorldPick`].
fn ingest_drag_world_picks(
    mut picks: MessageReader<GpuPickResolved>,
    mut world_pick: ResMut<DragWorldPick>,
) {
    for pick in picks.read() {
        if pick.purpose != PickPurpose::Drag {
            continue;
        }
        world_pick.hit = pick.hit.as_ref().map(|hit| match hit.resolution {
            PickResolution::Avatar { agent, worn: _ } => DragPickHit::Avatar(agent),
            PickResolution::ObjectFace { entity, .. } => DragPickHit::Object {
                entity,
                world_point: hit.world_point,
            },
            PickResolution::Terrain | PickResolution::Water => DragPickHit::Ground {
                world_point: hit.world_point,
            },
        });
    }
}

/// Submit the oldest queued [`PickProbes`] point as a pick — one at a time: a
/// frame's pick renders one pixel, so a probe still waiting for its frame holds
/// the next one back rather than piling up behind the cursor's consumers.
fn drive_pick_probes(mut probes: ResMut<PickProbes>, mut picker: ResMut<GpuPicker>) {
    if picker.has_queued(PickPurpose::Probe) {
        return;
    }
    if let Some(at) = probes.next_to_submit() {
        picker.request(at, PickPurpose::Probe);
    }
}

/// File every resolved probe pick back into [`PickProbes`].
fn ingest_pick_probes(mut picks: MessageReader<GpuPickResolved>, mut probes: ResMut<PickProbes>) {
    for pick in picks.read() {
        if pick.purpose != PickPurpose::Probe {
            continue;
        }
        let hit = pick.hit.as_ref().map(|hit| ProbeHit {
            target: match hit.resolution {
                PickResolution::Avatar { agent, worn } => ProbeTarget::Avatar { agent, worn },
                PickResolution::ObjectFace { scoped, face, .. } => {
                    ProbeTarget::Object { scoped, face }
                }
                PickResolution::Terrain => ProbeTarget::Ground,
                PickResolution::Water => ProbeTarget::Water,
            },
            world_point: hit.world_point,
        });
        probes.answer(pick.cursor, hit);
    }
}

/// The ECS half of picking, shared by the GPU rasteriser and the CPU
/// resolver: the registry with its tag assignment / freeing, the request
/// queue, the [`GpuPickResolved`] channel, the drag-pick consumers and the
/// [`PickProbes`] seam.
/// [`GpuPickPlugin`] and [`CpuPickResolverPlugin`] both add it (guarded), so
/// a headless world takes this half without the shader, the ID target or the
/// render pass.
#[derive(Debug, Default)]
pub struct PickRegistryPlugin;

impl Plugin for PickRegistryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PickRegistry>()
            .init_resource::<GpuPicker>()
            .init_resource::<DragPickActive>()
            .init_resource::<DragWorldPick>()
            .init_resource::<PickProbes>()
            .add_message::<GpuPickResolved>()
            .add_systems(
                Update,
                // Unordered, and safe unordered: no assignment system touches
                // the registry any more. Each only queues what it wants tagged,
                // and the allocation happens in the deferred command at the end
                // of the schedule ([`queue_pick_tags`]) — strictly after every
                // `Update` system, `free_pick_tags` included. So a slot freed
                // this frame is already back on the free list before anything
                // allocates, whichever order these four ran in, and a tag
                // captured before the free no longer resolves to the index
                // whatever reuses it ([[viewer-audit-gpu-pick-slot-lifecycle]]).
                (
                    assign_avatar_pick_tags,
                    assign_object_face_pick_tags,
                    assign_terrain_pick_tags,
                    assign_water_pick_tags,
                    free_pick_tags,
                ),
            )
            .add_systems(
                Update,
                (drive_drag_world_picks, ingest_drag_world_picks)
                    .chain()
                    .in_set(WorldPhase::DragPickResolved),
            )
            .add_systems(Update, (ingest_pick_probes, drive_pick_probes).chain());
    }
}

/// The GPU-picking plugin: [`PickRegistryPlugin`] plus the rasteriser — the
/// pick shader, the ID target and its readback resolve, the per-frame
/// submission, the pipeline pre-warm, and the render-world pass.
#[derive(Debug, Default)]
pub struct GpuPickPlugin;

impl Plugin for GpuPickPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            PICK_SHADER_HANDLE,
            "gpu_pick/pick.wesl",
            |source, _| Shader::from_wesl(
                source,
                "embedded://sl_viewer_world_view/gpu_pick/pick.wesl"
            )
        );
        if !app.is_plugin_added::<PickRegistryPlugin>() {
            app.add_plugins(PickRegistryPlugin);
        }
        app.init_resource::<GpuPickSubmission>()
            .init_resource::<GpuPickWarmSet>()
            .add_plugins((
                ExtractResourcePlugin::<GpuPickSubmission>::default(),
                ExtractResourcePlugin::<GpuPickWarmSet>::default(),
                ExtractResourcePlugin::<GpuPickTargets>::default(),
            ))
            .add_systems(Startup, setup_gpu_pick_targets)
            .add_systems(Update, collect_pick_warm_set)
            .add_systems(
                PostUpdate,
                // After visibility, so `ViewVisibility` is this frame's; the
                // extract then carries this frame's submission.
                submit_gpu_picks.after(VisibilitySystems::CheckVisibility),
            );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render::build_render_app(render_app);
    }
}

/// The ID-buffer render's headless double ([[viewer-cpu-pick-resolver]]):
/// [`PickRegistryPlugin`] plus a `MeshRayCast` in place of the rasteriser —
/// the same registry, the same request queue, the same [`GpuPickResolved`]
/// channel, so a fixture world without a renderer still classifies a pick
/// target through the real registry code. Never add it beside
/// [`GpuPickPlugin`]: whichever resolver runs first would drain the queue.
#[derive(Debug, Default)]
pub struct CpuPickResolverPlugin;

impl Plugin for CpuPickResolverPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<PickRegistryPlugin>() {
            app.add_plugins(PickRegistryPlugin);
        }
        app.add_systems(
            PostUpdate,
            // Where `submit_gpu_picks` sits, so consumers see the same one-frame
            // latency whichever resolver is installed.
            resolve_cpu_picks.after(VisibilitySystems::CheckVisibility),
        );
    }
}

/// The CPU double of `submit_gpu_picks` + `on_pick_readback` in one step:
/// drain this frame's requests, cast the cursor ray against the pick-tagged,
/// non-HUD world (inherited visibility — a headless world has no view to be
/// visible in), resolve the nearest hit through the registry, and deliver a
/// [`GpuPickResolved`] per purpose. A missing camera drops the requests
/// unanswered, exactly as the GPU submission does.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: the ray cast's inputs, the registry it resolves through, \
              the name tags beside it, the overlay touch block it honours and the writer \
              it answers on"
)]
fn resolve_cpu_picks(
    mut picker: ResMut<GpuPicker>,
    camera: Query<(&Camera, &GlobalTransform), With<ViewerCamera>>,
    tags: NameTagHitTest,
    tagged: Query<&PickId>,
    layers: Query<&RenderLayers>,
    mut ray_cast: MeshRayCast,
    registry: Res<PickRegistry>,
    touch: Option<Res<crate::rlv_overlay::RlvOverlayTouch>>,
    mut resolved: MessageWriter<GpuPickResolved>,
) {
    let Some(PickBatch {
        cursor,
        ignores_water,
        purposes,
    }) = picker.take_requests()
    else {
        return;
    };
    let Ok((camera, camera_transform)) = camera.single() else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(camera_transform, cursor) else {
        return;
    };
    // The rasteriser's candidate set, as a filter: pick-tagged, not on the
    // HUD layer (HUD attachments keep the orthographic `hud_pick` test), and
    // not water for a request that looks through it.
    let filter = |entity: Entity| {
        tagged
            .get(entity)
            .is_ok_and(|pick_id| !(ignores_water && is_water_tag(pick_id.0)))
            && !on_hud_layer(layers.get(entity).ok())
    };
    let settings = MeshRayCastSettings::default()
        .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Visible)
        .with_filter(&filter);
    let blocked = overlay_blocks(touch.as_deref(), cursor);
    let world = ray_cast
        .cast_ray(ray, &settings)
        .first()
        .and_then(|(entity, hit)| {
            let resolution = registry.resolve_entity(*entity)?;
            Some(GpuPickHit {
                resolution,
                world_point: hit.point,
                distance: hit.distance,
            })
        });
    let tag = name_tag_hit(&tags, cursor, ray, camera_transform);
    let hit = nearer_hit(world, tag).filter(|_| !blocked);
    for purpose in purposes {
        resolved.write(GpuPickResolved {
            purpose,
            cursor,
            ray,
            hit,
        });
    }
}

/// Look up the extracted GPU image of the ID target (used by the render
/// half; re-exported here so the render module needs no asset imports).
pub(crate) fn id_target_view<'a>(
    targets: &GpuPickTargets,
    gpu_images: &'a bevy::render::render_asset::RenderAssets<GpuImage>,
) -> Option<&'a bevy::render::render_resource::TextureView> {
    gpu_images
        .get(&targets.id_image)
        .map(|image| &image.texture_view)
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CircuitId, PrimFaceId, RegionLocalObjectId, ScopedObjectId, Uuid,
    };

    use super::{
        AvatarPickTarget, CLASS_AVATAR, CLASS_OBJECT_FACE, CLASS_TERRAIN, CLASS_WATER, CROP_PIXELS,
        GpuPickWarmSet, PICK_GENERATION_MASK, PICK_INDEX_MASK, PickId, PickRegistry,
        PickResolution, PrimFaceEntity, SceneObject, collect_pick_warm_set, crop_clip_from_world,
        decode_pick_tag, encode_pick_tag, parse_centre_pixel, unproject_centre,
    };

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// Tags round-trip through encode/decode across every class and
    /// generation, and an index or generation beyond its field is rejected.
    #[test]
    fn tag_encode_decode_round_trips() -> Result<(), TestError> {
        for class in [CLASS_AVATAR, CLASS_OBJECT_FACE, CLASS_TERRAIN, CLASS_WATER] {
            for generation in [0_u32, 1, 200, PICK_GENERATION_MASK] {
                for index in [0_u32, 1, 4095, PICK_INDEX_MASK] {
                    let tag = encode_pick_tag(class, generation, index).ok_or("encode in range")?;
                    assert_eq!(decode_pick_tag(tag), (class, generation, index));
                }
            }
        }
        assert_eq!(
            encode_pick_tag(CLASS_AVATAR, 0, PICK_INDEX_MASK.wrapping_add(1)),
            None,
            "an index beyond 20 bits must be rejected"
        );
        assert_eq!(
            encode_pick_tag(CLASS_AVATAR, PICK_GENERATION_MASK.wrapping_add(1), 0),
            None,
            "a generation beyond 8 bits must be rejected"
        );
        Ok(())
    }

    /// The pipeline pre-warm collection is **change-driven**: a mesh is emitted
    /// the frame it becomes pickable (or its mesh handle changes), and an
    /// unchanged pickable set collects nothing — it never re-scans every
    /// pick-tagged entity per frame ([[viewer-perf-pick-warm-set-scales-with-crowd]]).
    #[test]
    fn warm_set_is_change_driven_not_a_full_rescan() {
        let mut app = App::new();
        app.init_resource::<GpuPickWarmSet>();
        app.add_systems(Update, collect_pick_warm_set);

        // A freshly pick-tagged mesh is emitted on the frame it rezzes.
        let entity = app
            .world_mut()
            .spawn((Mesh3d(Handle::default()), PickId(1)))
            .id();
        app.update();
        assert_eq!(
            app.world().resource::<GpuPickWarmSet>().0.len(),
            1,
            "a newly pick-tagged mesh must be warmed at rez"
        );

        // Steady state: nothing changed, so nothing is collected — the previous
        // implementation rescanned every `With<PickId>` entity here.
        app.update();
        assert_eq!(
            app.world().resource::<GpuPickWarmSet>().0.len(),
            0,
            "an unchanged pickable set must not be re-collected every frame"
        );

        // A mesh-handle swap on an already-pickable entity (placeholder →
        // decoded mesh) re-emits it, so its new layout still warms at rez.
        if let Some(mut mesh) = app.world_mut().get_mut::<Mesh3d>(entity) {
            mesh.0 = Handle::default();
        }
        app.update();
        assert_eq!(
            app.world().resource::<GpuPickWarmSet>().0.len(),
            1,
            "a changed mesh handle must re-warm at rez, not defer to first pick"
        );
    }

    /// A name tag weighs in against what is drawn by distance: the nearer one
    /// is the pick, a tag at the same distance wins (the reference tests tags
    /// against the segment the world hit has shortened, its end included), and
    /// either alone is the answer.
    #[test]
    fn the_nearer_of_the_drawn_hit_and_the_name_tag_is_the_pick() {
        let [face] = test_entities::<1>();
        let agent = AgentKey::from(Uuid::from_u128(0x7A6));
        let world = |distance: f32| super::GpuPickHit {
            resolution: PickResolution::ObjectFace {
                entity: face,
                scoped: scoped(3),
                face: PrimFaceId::new(0),
            },
            world_point: Vec3::new(0.0, 0.0, -distance),
            distance,
        };
        let tag = |distance: f32| super::GpuPickHit {
            resolution: PickResolution::Avatar { agent, worn: None },
            world_point: Vec3::new(0.0, 0.0, -distance),
            distance,
        };
        let resolution = |hit: Option<super::GpuPickHit>| hit.map(|hit| hit.resolution);
        assert_eq!(
            resolution(super::nearer_hit(Some(world(8.0)), Some(tag(5.0)))),
            Some(PickResolution::Avatar { agent, worn: None }),
            "a tag whose avatar stands in front of the prim is the pick"
        );
        assert_eq!(
            resolution(super::nearer_hit(Some(world(3.0)), Some(tag(5.0)))),
            resolution(Some(world(3.0))),
            "a prim in front of the tagged avatar hides its tag"
        );
        assert_eq!(
            resolution(super::nearer_hit(Some(world(5.0)), Some(tag(5.0)))),
            Some(PickResolution::Avatar { agent, worn: None }),
            "at the same distance the tag wins"
        );
        assert_eq!(
            resolution(super::nearer_hit(None, Some(tag(5.0)))),
            Some(PickResolution::Avatar { agent, worn: None }),
            "a tag over the sky is still the pick"
        );
        assert_eq!(
            resolution(super::nearer_hit(Some(world(3.0)), None)),
            resolution(Some(world(3.0)))
        );
        assert_eq!(resolution(super::nearer_hit(None, None)), None);
    }

    /// A convenience scoped id for the registry tests.
    fn scoped(id: u32) -> ScopedObjectId {
        ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId::new(id))
    }

    /// A headless app carrying the CPU pick resolver: transforms, a manual
    /// clock (the drag driver reads `Time`), a mesh store for the ray cast,
    /// and the resolver plugin itself.
    fn pick_app() -> App {
        let mut app = App::new();
        app.add_plugins((bevy::transform::TransformPlugin, bevy::time::TimePlugin));
        app.init_resource::<Assets<Mesh>>();
        app.add_plugins(super::CpuPickResolverPlugin);
        app
    }

    /// A hand-filled [`ViewerCamera`] at `z = +10` looking at the origin: a
    /// 90° square projection over a 200²-pixel target, so the cursor centre
    /// `(100, 100)` rays straight down `-Z`.
    fn spawn_pick_camera(app: &mut App) {
        app.world_mut().spawn((
            Camera {
                computed: bevy::camera::ComputedCameraValues {
                    clip_from_view: bevy::math::proj::perspective_infinite_reverse(
                        core::f32::consts::FRAC_PI_2,
                        1.0,
                        0.1,
                    ),
                    target_info: Some(bevy::camera::RenderTargetInfo {
                        physical_size: UVec2::new(200, 200),
                        scale_factor: 1.0,
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
            Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
            GlobalTransform::from(
                Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
            ),
            sl_viewer_world_api::ViewerCamera,
        ));
    }

    /// Spawn a 2 m cube at `at` with everything the ray cast's culling query
    /// requires (visibility marked visible by hand — no visibility plugin in
    /// the fixture app), returning its entity.
    fn spawn_cuboid(app: &mut App, at: Vec3) -> Result<Entity, TestError> {
        let mesh = Mesh::from(Cuboid::new(2.0, 2.0, 2.0));
        let aabb = bevy::camera::primitives::MeshAabb::get_aabb(&mesh).ok_or("cuboid aabb")?;
        let handle = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
        Ok(app
            .world_mut()
            .spawn((
                Mesh3d(handle),
                Transform::from_translation(at),
                GlobalTransform::from(Transform::from_translation(at)),
                bevy::camera::visibility::InheritedVisibility::VISIBLE,
                bevy::camera::visibility::ViewVisibility::default(),
                aabb,
            ))
            .id())
    }

    /// Tag `entity` as face 0 of `scoped(id)` through the real registry.
    fn tag_object_face(app: &mut App, entity: Entity, id: u32) -> Result<(), TestError> {
        let tag = app
            .world_mut()
            .resource_mut::<PickRegistry>()
            .alloc_object_face(entity, scoped(id), PrimFaceId::new(0))
            .ok_or("slot space")?;
        app.world_mut().entity_mut(entity).insert(PickId(tag));
        Ok(())
    }

    /// Tag `entity` as water, as [`super::assign_water_pick_tags`] does.
    fn tag_water(app: &mut App, entity: Entity) -> Result<(), TestError> {
        let tag = encode_pick_tag(CLASS_WATER, 0, 0).ok_or("the water tag")?;
        app.world_mut()
            .resource_mut::<PickRegistry>()
            .note_fixed(entity, tag);
        app.world_mut().entity_mut(entity).insert(PickId(tag));
        Ok(())
    }

    /// Queue one Touch pick at `cursor`, run a frame, and drain the answers.
    fn pick_at(app: &mut App, cursor: Vec2) -> Vec<super::GpuPickResolved> {
        pick_for(app, cursor, super::PickPurpose::Touch)
    }

    /// Queue one pick at `cursor` for `purpose`, run a frame, and drain the
    /// answers.
    fn pick_for(
        app: &mut App,
        cursor: Vec2,
        purpose: super::PickPurpose,
    ) -> Vec<super::GpuPickResolved> {
        app.world_mut()
            .resource_mut::<super::GpuPicker>()
            .request(cursor, purpose);
        app.update();
        app.world_mut()
            .resource_mut::<Messages<super::GpuPickResolved>>()
            .drain()
            .collect()
    }

    /// **A recycled slot does not answer the old object's click**
    /// ([[viewer-audit-gpu-pick-slot-lifecycle]]).
    ///
    /// The GPU writes a tag into the ID target and the readback resolves it two
    /// to three frames later. In between, the face it named can be despawned
    /// (a derender, an object removed, a region purge) and its slot index
    /// handed to something else — so the tag captured over one object would be
    /// resolved against whatever took its place, and the click would land on
    /// the wrong thing entirely. The generation packed into the tag is what
    /// makes the stale one refuse to resolve.
    #[test]
    fn a_recycled_slot_refuses_the_stale_tag() -> Result<(), TestError> {
        let mut registry = PickRegistry::default();
        let [face, replacement] = test_entities::<2>();

        let stale = registry
            .alloc_object_face(face, scoped(7), PrimFaceId::new(2))
            .ok_or("alloc")?;
        // The click is captured here — over object 7, face 2.
        assert_eq!(
            registry.resolve(stale),
            Some(PickResolution::ObjectFace {
                entity: face,
                scoped: scoped(7),
                face: PrimFaceId::new(2),
            })
        );

        // …and before the readback lands, that face goes and a different
        // object's face takes the freed index.
        registry.free_entity(face);
        let fresh = registry
            .alloc_object_face(replacement, scoped(99), PrimFaceId::new(0))
            .ok_or("realloc")?;
        let (_stale_class, _stale_generation, stale_index) = decode_pick_tag(stale);
        let (_class, _generation, fresh_index) = decode_pick_tag(fresh);
        assert_eq!(
            stale_index, fresh_index,
            "this test is only meaningful while the index is genuinely recycled"
        );

        assert_eq!(
            registry.resolve(stale),
            None,
            "the captured tag names an index that has moved on — it must resolve \
             to nothing, not to object 99"
        );
        assert_eq!(
            registry.resolve(fresh),
            Some(PickResolution::ObjectFace {
                entity: replacement,
                scoped: scoped(99),
                face: PrimFaceId::new(0),
            }),
            "while the new occupant's own tag resolves normally"
        );
        Ok(())
    }

    /// **A tag lost to a despawn leaks no slot**
    /// ([[viewer-audit-gpu-pick-slot-lifecycle]]).
    ///
    /// The assignment query runs against the world as it stands, but the
    /// component insert is deferred — so an entity despawned in between (an
    /// object removed by an earlier event in the same frame) never receives its
    /// [`PickId`]. Without one, no `RemovedComponents<PickId>` ever fires for
    /// it, so the slot it was allocated and its `entity_tags` entry used to be
    /// held for the rest of the session.
    ///
    /// Reproduced exactly: run the assignment system, despawn the face before
    /// its commands apply, then apply them.
    #[test]
    fn a_face_despawned_before_the_insert_leaks_no_slot() -> Result<(), TestError> {
        use bevy::ecs::system::SystemState;

        /// The parameters `assign_object_face_pick_tags` takes, as one named
        /// `SystemState` tuple (to satisfy `type_complexity`).
        type AssignParams<'w, 's> = (
            Query<
                'w,
                's,
                (Entity, &'static PrimFaceEntity),
                (With<Mesh3d>, Without<PickId>, Without<AvatarPickTarget>),
            >,
            Query<'w, 's, &'static SceneObject>,
            Query<'w, 's, &'static ChildOf>,
            Commands<'w, 's>,
        );

        let mut world = World::new();
        world.init_resource::<PickRegistry>();
        let object = world
            .spawn(SceneObject {
                scoped_id: scoped(7),
                category: sl_viewer_world_objects::objects::ObjectCategory::Prim,
            })
            .id();
        let face = world
            .spawn((
                Mesh3d(Handle::default()),
                PrimFaceEntity {
                    face_id: PrimFaceId::new(0),
                },
                ChildOf(object),
            ))
            .id();

        let mut params: SystemState<AssignParams> = SystemState::new(&mut world);
        {
            let (untagged, scene, parents, mut commands) = params
                .get_mut(&mut world)
                .map_err(|error| format!("system params: {error}"))?;
            super::assign_object_face_pick_tags(untagged, scene, parents, commands.reborrow());
        }
        // The despawn that used to win the race: after the query, before the
        // commands apply.
        world.entity_mut(face).despawn();
        params.apply(&mut world);

        let registry = world.resource::<PickRegistry>();
        assert_eq!(
            registry.resolve_entity(face),
            None,
            "a face that never received its PickId must hold no tag"
        );
        assert!(
            registry.entity_tags.is_empty(),
            "and no entity_tags entry, which nothing would ever remove: {:?}",
            registry.entity_tags
        );
        assert!(
            registry
                .object_slots
                .iter()
                .all(|entry| entry.slot.is_none()),
            "and no allocated slot, which nothing would ever free"
        );
        Ok(())
    }

    /// **The CPU resolver's teeth** ([[viewer-cpu-pick-resolver]]): a pick on
    /// the fat prim resolves to its face with a world point on its near
    /// surface; a pick beside every fixture is delivered as a miss, not
    /// swallowed.
    #[test]
    fn cpu_pick_hits_the_tagged_face_and_misses_beside_it() -> Result<(), TestError> {
        let mut app = pick_app();
        spawn_pick_camera(&mut app);
        let cube = spawn_cuboid(&mut app, Vec3::ZERO)?;
        tag_object_face(&mut app, cube, 7)?;
        app.update();

        let answers = pick_at(&mut app, Vec2::new(100.0, 100.0));
        let hit = answers
            .first()
            .and_then(|answer| answer.hit.as_ref())
            .ok_or("the centre pick must hit")?;
        assert_eq!(
            hit.resolution,
            PickResolution::ObjectFace {
                entity: cube,
                scoped: scoped(7),
                face: PrimFaceId::new(0),
            }
        );
        assert!(
            (hit.world_point.z - 1.0).abs() < 1e-3,
            "the hit must land on the cube's near surface (z = +1), got {}",
            hit.world_point
        );
        assert!(
            (hit.distance - 8.9).abs() < 1e-3,
            "the ray starts on the near plane (0.1 in front of the camera at \
             z = 10), the face sits at z = 1: distance 8.9, got {}",
            hit.distance
        );

        // Beside the cube: a delivered miss (hit `None`), not silence.
        let answers = pick_at(&mut app, Vec2::new(5.0, 5.0));
        let beside = answers.first().ok_or("a miss must still be delivered")?;
        assert!(
            beside.hit.is_none(),
            "nothing sits under (5, 5), so the pick must miss"
        );
        Ok(())
    }

    /// **Untagged parity with the ID buffer**: the rasteriser never draws an
    /// untagged mesh, so an untagged occluder in front must not swallow the
    /// pick — the tagged cube behind it is still the answer.
    #[test]
    fn an_untagged_occluder_does_not_swallow_the_pick() -> Result<(), TestError> {
        let mut app = pick_app();
        spawn_pick_camera(&mut app);
        let cube = spawn_cuboid(&mut app, Vec3::ZERO)?;
        tag_object_face(&mut app, cube, 7)?;
        // In front of the tagged cube, never tagged.
        let _occluder = spawn_cuboid(&mut app, Vec3::new(0.0, 0.0, 5.0))?;
        app.update();

        let answers = pick_at(&mut app, Vec2::new(100.0, 100.0));
        let hit = answers
            .first()
            .and_then(|answer| answer.hit.as_ref())
            .ok_or("the pick must reach the tagged cube")?;
        assert!(
            matches!(
                hit.resolution,
                PickResolution::ObjectFace { entity, .. } if entity == cube
            ),
            "the untagged occluder must be invisible to the pick, got {:?}",
            hit.resolution
        );
        Ok(())
    }

    /// **HUD exclusion**: a pick-tagged entity on the HUD render layer is not
    /// a world pick target (HUD attachments keep the orthographic `hud_pick`
    /// test), so with only a HUD entity under the cursor the pick misses.
    #[test]
    fn a_hud_layer_entity_is_not_a_world_pick() -> Result<(), TestError> {
        let mut app = pick_app();
        spawn_pick_camera(&mut app);
        let hud = spawn_cuboid(&mut app, Vec3::ZERO)?;
        tag_object_face(&mut app, hud, 7)?;
        app.world_mut()
            .entity_mut(hud)
            .insert(bevy::camera::visibility::RenderLayers::layer(
                sl_viewer_world_api::HUD_RENDER_LAYER,
            ));
        app.update();

        let answers = pick_at(&mut app, Vec2::new(100.0, 100.0));
        let answer = answers.first().ok_or("a miss must still be delivered")?;
        assert!(
            answer.hit.is_none(),
            "a HUD-layer entity must not resolve as a world pick"
        );
        Ok(())
    }

    /// **A focus pick and a touch at one pixel get separate submissions**: the
    /// focus pick's draw leaves the water out, so whichever shared the other's
    /// would be answered from the wrong draw. The requests that agree about the
    /// water still share one.
    #[test]
    fn requests_that_disagree_about_water_are_submitted_apart() {
        use super::{GpuPicker, PickBatch, PickPurpose};
        let at = Vec2::new(100.0, 100.0);
        let focus = PickPurpose::Focus { click: 1 };
        let mut picker = GpuPicker::default();
        picker.request(at, PickPurpose::Hover);
        picker.request(at, focus);
        picker.request(at, PickPurpose::Media);
        assert_eq!(
            picker.take_requests(),
            Some(PickBatch {
                cursor: at,
                ignores_water: false,
                purposes: vec![PickPurpose::Hover, PickPurpose::Media],
            }),
            "the picks that see the water share a submission without the focus pick"
        );
        assert_eq!(
            picker.take_requests(),
            Some(PickBatch {
                cursor: at,
                ignores_water: true,
                purposes: vec![focus],
            }),
            "the focus pick gets the next one, without the water"
        );
        assert_eq!(picker.take_requests(), None, "nothing is left queued");
    }

    /// **The CPU resolver looks through water for a focus pick alone**: with
    /// water in front of a prim, a focus pick answers with the prim and a touch
    /// still answers with the water.
    #[test]
    fn a_focus_pick_reaches_what_is_under_water() -> Result<(), TestError> {
        let mut app = pick_app();
        spawn_pick_camera(&mut app);
        let cube = spawn_cuboid(&mut app, Vec3::ZERO)?;
        tag_object_face(&mut app, cube, 7)?;
        let water = spawn_cuboid(&mut app, Vec3::new(0.0, 0.0, 5.0))?;
        tag_water(&mut app, water)?;
        app.update();

        let at = Vec2::new(100.0, 100.0);
        let focus = super::PickPurpose::Focus { click: 1 };
        let hit_of = |answers: Vec<super::GpuPickResolved>| {
            answers
                .first()
                .and_then(|answer| answer.hit)
                .map(|hit| hit.resolution)
        };
        assert!(
            matches!(
                hit_of(pick_for(&mut app, at, focus)),
                Some(PickResolution::ObjectFace { entity, .. }) if entity == cube
            ),
            "a focus pick must answer with the prim under the water"
        );
        assert_eq!(
            hit_of(pick_at(&mut app, at)),
            Some(PickResolution::Water),
            "a touch must still stop at the water"
        );
        Ok(())
    }

    /// **The shader picker's draw leaves water out for a focus pick alone**:
    /// what is under the water can only reach the ID target if the water is not
    /// drawn over it.
    #[test]
    fn a_focus_submission_draws_no_water() -> Result<(), TestError> {
        use bevy::camera::visibility::ViewVisibility;

        let mut app = App::new();
        app.init_resource::<PickRegistry>()
            .init_resource::<super::GpuPicker>()
            .init_resource::<super::GpuPickSubmission>()
            .init_resource::<Assets<Mesh>>()
            .add_message::<super::GpuPickResolved>()
            .add_systems(Update, super::submit_gpu_picks);
        spawn_pick_camera(&mut app);
        let cube = spawn_cuboid(&mut app, Vec3::ZERO)?;
        tag_object_face(&mut app, cube, 7)?;
        let water = spawn_cuboid(&mut app, Vec3::new(0.0, 0.0, 5.0))?;
        tag_water(&mut app, water)?;
        for entity in [cube, water] {
            app.world_mut()
                .entity_mut(entity)
                .insert(ViewVisibility::VISIBLE);
        }

        let mut drawn_for = |purpose| -> Vec<Entity> {
            app.world_mut()
                .resource_mut::<super::GpuPicker>()
                .request(Vec2::new(100.0, 100.0), purpose);
            app.update();
            let mut drawn: Vec<Entity> = app
                .world()
                .resource::<super::GpuPickSubmission>()
                .items
                .iter()
                .map(|item| item.entity)
                .collect();
            drawn.sort();
            drawn
        };
        let mut both = vec![cube, water];
        both.sort();
        assert_eq!(
            drawn_for(super::PickPurpose::Touch),
            both,
            "a touch draws the water with what it covers"
        );
        assert_eq!(
            drawn_for(super::PickPurpose::Focus { click: 1 }),
            vec![cube],
            "a focus pick draws only what the water covers"
        );
        Ok(())
    }

    /// Distinct fresh entities for registry tests (real ids, no live world
    /// needed afterwards).
    fn test_entities<const N: usize>() -> [Entity; N] {
        let mut world = World::new();
        core::array::from_fn(|_index| world.spawn_empty().id())
    }

    /// Avatar slots are shared per `(agent, worn)`, reference-counted, and
    /// freed (and reusable) once the last entity is gone.
    #[test]
    fn registry_avatar_slots_share_refcount_and_free() -> Result<(), TestError> {
        let mut registry = PickRegistry::default();
        let agent = AgentKey::from(Uuid::from_u128(0xA));
        let [body_a, body_b, worn] = test_entities::<3>();
        let tag_a = registry
            .alloc_avatar(body_a, agent, None)
            .ok_or("alloc a")?;
        let tag_b = registry
            .alloc_avatar(body_b, agent, None)
            .ok_or("alloc b")?;
        assert_eq!(tag_a, tag_b, "same (agent, worn) shares one slot");
        let tag_worn = registry
            .alloc_avatar(worn, agent, Some(scoped(42)))
            .ok_or("alloc worn")?;
        assert!(tag_worn != tag_a, "a worn submesh gets its own slot");
        assert_eq!(
            registry.resolve(tag_worn),
            Some(PickResolution::Avatar {
                agent,
                worn: Some(scoped(42))
            })
        );
        // Dropping one body entity keeps the shared slot alive.
        registry.free_entity(body_a);
        assert_eq!(
            registry.resolve(tag_a),
            Some(PickResolution::Avatar { agent, worn: None })
        );
        // Dropping the last frees it.
        registry.free_entity(body_b);
        assert_eq!(registry.resolve(tag_a), None, "freed slot resolves to none");
        // The freed index is reused — but at a new generation, so the tag the
        // old occupant's submeshes carried is not handed out again.
        let again = registry
            .alloc_avatar(body_a, agent, None)
            .ok_or("realloc")?;
        let (_class, generation, index) = decode_pick_tag(again);
        let (_was_class, was_generation, was_index) = decode_pick_tag(tag_a);
        assert_eq!(index, was_index, "the freed slot index is reused");
        assert!(
            generation != was_generation,
            "but at a new generation, so a tag captured before the free cannot match"
        );
        assert_eq!(registry.resolve(tag_a), None, "and the old tag stays dead");
        Ok(())
    }

    /// Object-face slots are per entity, resolve to their identity, and free
    /// back into the free list on removal.
    #[test]
    fn registry_object_faces_alloc_resolve_free() -> Result<(), TestError> {
        let mut registry = PickRegistry::default();
        let [face_a, face_b] = test_entities::<2>();
        let tag_a = registry
            .alloc_object_face(face_a, scoped(7), PrimFaceId::new(0))
            .ok_or("alloc a")?;
        let tag_b = registry
            .alloc_object_face(face_b, scoped(7), PrimFaceId::new(3))
            .ok_or("alloc b")?;
        assert!(tag_a != tag_b, "every face entity has its own slot");
        assert_eq!(
            registry.resolve(tag_b),
            Some(PickResolution::ObjectFace {
                entity: face_b,
                scoped: scoped(7),
                face: PrimFaceId::new(3)
            })
        );
        registry.free_entity(face_a);
        assert_eq!(registry.resolve(tag_a), None);
        let reused = registry
            .alloc_object_face(face_a, scoped(9), PrimFaceId::new(1))
            .ok_or("realloc")?;
        let (_class, generation, index) = decode_pick_tag(reused);
        let (_was_class, was_generation, was_index) = decode_pick_tag(tag_a);
        assert_eq!(index, was_index, "the freed slot index is reused");
        assert!(
            generation != was_generation,
            "but at a new generation, so the previous occupant's tag is not reissued"
        );
        // Tag 0 (the cleared background) never resolves.
        assert_eq!(registry.resolve(0), None);
        Ok(())
    }

    /// A world point projected through the cropped clip lands on NDC (0, 0)
    /// when the cursor is its screen pixel, and the unprojection returns it.
    #[test]
    fn crop_projects_the_cursor_to_centre_and_unprojects_back() -> Result<(), TestError> {
        let viewport = Vec2::new(1280.0, 720.0);
        let clip_from_view = bevy::math::proj::perspective_infinite_reverse(
            60_f32.to_radians(),
            viewport.x / viewport.y,
            0.1,
        );
        // A camera at +10 Z looking at the origin (the default -Z forward).
        let view_from_world =
            Mat4::from(GlobalTransform::from_xyz(0.0, 0.0, 10.0).affine()).inverse();
        let world_point = Vec3::new(1.5, -0.75, 2.0);
        // Where the plain projection puts the point on screen.
        let clip = clip_from_view
            .mul_mat4(&view_from_world)
            .mul_vec4(world_point.extend(1.0));
        let ndc = Vec3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
        let cursor = Vec2::new(
            f32::midpoint(ndc.x, 1.0) * viewport.x,
            (1.0 - ndc.y) * 0.5 * viewport.y,
        );
        let cropped = crop_clip_from_world(clip_from_view, view_from_world, cursor, viewport);
        let crop_clip = cropped.mul_vec4(world_point.extend(1.0));
        let crop_ndc = Vec2::new(crop_clip.x / crop_clip.w, crop_clip.y / crop_clip.w);
        assert!(
            crop_ndc.length() < 1.0e-4,
            "the cursor's point must land at the crop centre, got {crop_ndc:?}"
        );
        // A point half a crop to the right lands at NDC x = +1.
        let cursor_off = Vec2::new(cursor.x - CROP_PIXELS * 0.5, cursor.y);
        let cropped_off =
            crop_clip_from_world(clip_from_view, view_from_world, cursor_off, viewport);
        let off_clip = cropped_off.mul_vec4(world_point.extend(1.0));
        assert!(
            (off_clip.x / off_clip.w - 1.0).abs() < 1.0e-3,
            "half a crop off-centre must land at the crop edge"
        );
        // The unprojection inverts the projection at the centre.
        let depth = crop_clip.z / crop_clip.w;
        let back = unproject_centre(&cropped.inverse(), depth).ok_or("unproject")?;
        assert!(
            back.distance(world_point) < 1.0e-3,
            "unproject must invert the crop projection, got {back:?} for {world_point:?}"
        );
        Ok(())
    }

    /// A submission hands each static draw its entity's own world transform
    /// and the cropped `clip_from_world` apart, for the shader to apply in
    /// turn — never their product, which rounds differently per entity (see
    /// [`a_seam_vertex_lands_at_one_clip_position_from_both_patches`]).
    #[test]
    fn a_submission_keeps_the_world_transform_apart_from_the_crop() -> Result<(), TestError> {
        use bevy::camera::visibility::ViewVisibility;

        let mut app = App::new();
        app.init_resource::<PickRegistry>()
            .init_resource::<super::GpuPicker>()
            .init_resource::<super::GpuPickSubmission>()
            .init_resource::<Assets<Mesh>>()
            .add_message::<super::GpuPickResolved>()
            .add_systems(Update, super::submit_gpu_picks);
        spawn_pick_camera(&mut app);
        let at = Vec3::new(0.25, -0.5, 1.0);
        let cube = spawn_cuboid(&mut app, at)?;
        tag_object_face(&mut app, cube, 7)?;
        app.world_mut()
            .entity_mut(cube)
            .insert(ViewVisibility::VISIBLE);
        let cursor = Vec2::new(100.0, 100.0);
        app.world_mut()
            .resource_mut::<super::GpuPicker>()
            .request(cursor, super::PickPurpose::Touch);
        app.update();

        let submission = app.world().resource::<super::GpuPickSubmission>();
        let item = submission.items.first().ok_or("the cube is drawn")?;
        assert_eq!(item.world_from_local, Mat4::from_translation(at));
        let camera = Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y);
        let expected = crop_clip_from_world(
            bevy::math::proj::perspective_infinite_reverse(core::f32::consts::FRAC_PI_2, 1.0, 0.1),
            Mat4::from(GlobalTransform::from(camera).affine()).inverse(),
            cursor,
            Vec2::new(200.0, 200.0),
        );
        assert_eq!(submission.clip_from_world, expected);
        Ok(())
    }

    /// **The pick is watertight along a terrain patch seam**
    /// ([[test-e2e-land-owner-ground-probe-silent-after-raw-upload]]).
    ///
    /// Two neighbouring patches share the vertices of their common edge, each
    /// in its own local frame. Taken to the world first, a shared vertex is
    /// the same exact point from both (whole metres add exactly), so the
    /// cropped `clip_from_world` puts it at one clip position — what the
    /// visible pass does too, and what keeps a pick sampled exactly on it
    /// from falling between the two. Folding the two matrices into one per
    /// entity first, as the pick did, rounds the product differently for each
    /// patch: from some camera poses the vertex lands a hair apart from each,
    /// and an aim at a grid point on the seam looked through the crack to the
    /// water behind for as long as the camera held that pose.
    #[test]
    fn a_seam_vertex_lands_at_one_clip_position_from_both_patches() {
        let viewport = Vec2::new(1920.0, 1080.0);
        let clip_from_view = bevy::math::proj::perspective_infinite_reverse(
            60_f32.to_radians(),
            viewport.x / viewport.y,
            0.1,
        );
        // Patch rows 7 and 8 at column 8 of the region at the scene origin
        // (Bevy `z` is minus the region's `y`), and the grid point (136, 128)
        // on their seam, 25 m up, in each patch's own frame.
        let south = Mat4::from_translation(Vec3::new(128.0, 0.0, -112.0));
        let north = Mat4::from_translation(Vec3::new(128.0, 0.0, -128.0));
        let from_south = Vec4::new(8.0, 25.0, -16.0, 1.0);
        let from_north = Vec4::new(8.0, 25.0, 0.0, 1.0);
        let point = Vec3::new(136.0, 25.0, -128.0);
        let mut folded_apart = 0_u32;
        for step in 0_u8..64 {
            let turn = f32::from(step) * 0.1;
            let eye = point + Vec3::new(-7.0 * turn.cos(), 0.9 + 0.05 * turn, 7.0 * turn.sin());
            let view_from_world = Mat4::from(
                GlobalTransform::from(Transform::from_translation(eye).looking_at(point, Vec3::Y))
                    .affine(),
            )
            .inverse();
            let plain = clip_from_view
                .mul_mat4(&view_from_world)
                .mul_vec4(point.extend(1.0));
            let cursor = Vec2::new(
                f32::midpoint(plain.x / plain.w, 1.0) * viewport.x,
                (1.0 - plain.y / plain.w) * 0.5 * viewport.y,
            );
            let clip_from_world =
                crop_clip_from_world(clip_from_view, view_from_world, cursor, viewport);
            assert_eq!(
                clip_from_world.mul_vec4(south.mul_vec4(from_south)),
                clip_from_world.mul_vec4(north.mul_vec4(from_north)),
                "world first, the seam vertex must land at one clip position (eye {eye:?})"
            );
            if clip_from_world.mul_mat4(&south).mul_vec4(from_south)
                != clip_from_world.mul_mat4(&north).mul_vec4(from_north)
            {
                folded_apart = folded_apart.saturating_add(1);
            }
        }
        assert!(
            folded_apart > 0,
            "folded per patch, the seam vertex lands apart from some pose — the crack this rules \
             out"
        );
    }

    /// The centre-pixel parse reads the tag / depth / sequence words from a
    /// row-padded readback buffer.
    #[test]
    fn centre_pixel_parses_from_padded_rows() -> Result<(), TestError> {
        // 9 rows at a 256-byte padded stride (the wgpu copy alignment).
        let stride = 256_usize;
        let mut data = vec![0_u8; stride.checked_mul(9).ok_or("size")?];
        let offset = stride
            .checked_mul(4)
            .and_then(|row| row.checked_add(4_usize.checked_mul(16)?))
            .ok_or("offset")?;
        let tag = 0x2000_002A_u32;
        let depth = 0.625_f32;
        let sequence = 77_u32;
        let mut write = |at: usize, value: u32| -> Result<(), TestError> {
            let bytes = value.to_ne_bytes();
            data.get_mut(at..at.checked_add(4).ok_or("range")?)
                .ok_or("in bounds")?
                .copy_from_slice(&bytes);
            Ok(())
        };
        write(offset, tag)?;
        write(offset.checked_add(4).ok_or("o4")?, depth.to_bits())?;
        write(offset.checked_add(8).ok_or("o8")?, sequence)?;
        let (got_tag, got_depth, got_sequence) = parse_centre_pixel(&data).ok_or("parse")?;
        assert_eq!(got_tag, tag);
        assert_eq!(got_sequence, sequence);
        assert!((got_depth - depth).abs() < f32::EPSILON);
        Ok(())
    }
}
