//! The in-world object graph.
//!
//! What the simulator streams about every prim in the scene, folded into one
//! entity per object: the identities, the entities, the shape fingerprints and
//! the wire-side blocks the edit, pick, physics, minimap and render-cost
//! surfaces all read. The *systems* that produce it — the tessellation, the
//! asset fetches, the deferred builds — stay in the world layer above.

use crate::object_flags::{
    FLAGS_ALLOW_INVENTORY_DROP, FLAGS_OBJECT_COPY, FLAGS_OBJECT_MODIFY, FLAGS_OBJECT_MOVE,
    FLAGS_OBJECT_YOU_OWNER, FLAGS_PHANTOM, is_hud_point,
};
use crate::world_vocabulary::AvatarState;
use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, MeshKey, Object, ObjectExtraParams, ObjectKey, ParticleSystem, PrimLod,
    PrimShapeParams, RegionHandle, ScopedObjectId, SculptOrMeshKey, TextureAnimation, TextureKey,
    TreeLod, Uuid, pcode,
};

/// The shape-defining parameters of an object, compared between updates so a
/// motion-only update never triggers a re-tessellation. Deliberately excludes
/// the object's position/rotation/scale (which live in the `Transform`, not the
/// mesh) — only a change here means the geometry must be rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeFingerprint {
    /// The object class byte.
    pcode: u8,
    /// The quantized path/profile shape parameters of a volume prim.
    shape: PrimShapeParams,
    /// The sculpt/mesh key and type byte, when the object is a sculpt or mesh.
    sculpt: Option<(SculptOrMeshKey, u8)>,
    /// For a **grass** clump only: the object's X/Y scale (in millimetres) that
    /// sets the blade-centre spread. `None` for every other category, so a resize
    /// rebuilds only a grass patch — whose blade geometry is generated with the
    /// scale baked in (P26.3) — and never a prim / mesh / sculpt / tree (whose
    /// scale rides the geometry holder, so a resize needs no rebuild).
    pub grass_spread: Option<(i32, i32)>,
    /// For a **flexi** prim (P32.2): the flexible block's softness (`Some(0..3)`),
    /// else `None`. A flexi prim's geometry is built at a section count of
    /// `1 << softness`, so toggling flexi on / off or changing the softness must
    /// rebuild the faces (and re-seed the chain state); the other flexi params
    /// (tension / gravity / …) drive the sim live and need no rebuild, so they are
    /// deliberately excluded.
    flexi_softness: Option<u8>,
}

impl ShapeFingerprint {
    /// The object-class byte this shape was fingerprinted from.
    ///
    /// The scene dump names an object's class the way the reference viewer
    /// spells it, and this is where the viewer already keeps the byte — the
    /// alternative being a second copy of it on every tracked object.
    #[must_use]
    pub const fn pcode(&self) -> u8 {
        self.pcode
    }

    /// The mesh asset this shape is drawn from, when the object is a mesh
    /// (rather than a prim or a sculpt).
    #[must_use]
    pub const fn mesh_key(&self) -> Option<MeshKey> {
        match self.sculpt {
            Some((SculptOrMeshKey::Mesh(key), _sculpt_type)) => Some(key),
            Some((SculptOrMeshKey::Sculpt(_), _)) | None => None,
        }
    }

    /// The shape fingerprint of `object`.
    #[must_use]
    pub fn of(object: &Object) -> Self {
        Self {
            pcode: object.pcode,
            shape: object.shape,
            sculpt: object
                .extra
                .sculpt
                .map(|sculpt| (sculpt.texture, sculpt.sculpt_type)),
            grass_spread: (object.pcode == pcode::GRASS).then(|| {
                // Quantise to millimetres so the fingerprint stays `Eq`; grass is
                // rebuilt when its clump-defining scale changes by ≥ 1 mm.
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "object scale in mm is far inside i32 range"
                )]
                (
                    (object.scale.x * 1000.0).round() as i32,
                    (object.scale.y * 1000.0).round() as i32,
                )
            }),
            flexi_softness: object.extra.flexible.as_ref().map(|flexi| flexi.softness),
        }
    }
}

/// Per-object viewer-side bookkeeping, paired with the object's `SceneObject`
/// entity.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one object (root, parented, animated, a local echo               pending), not a state machine folded into flags"
)]
pub struct TrackedObject {
    /// The entity rendering this object: carries its position/rotation and is the
    /// parent linkset children and attachments hang off. It has **no scale** (see
    /// `object_transform`).
    pub entity: Entity,
    /// The object's full asset [`ObjectKey`] (the region-independent UUID), kept so
    /// an animesh root can be matched to the `ObjectAnimation` (`object_id`) that
    /// drives its control avatar (P29) and its control avatar pruned when the object
    /// is gone. Distinct from the region-scoped local id this object is keyed by.
    pub full_key: ObjectKey,
    /// The per-object geometry holder — a child of [`entity`](Self::entity)
    /// carrying the object's Second Life scale, onto which this object's own faces
    /// are parented so the scale never reaches the child prims below it.
    pub geometry: Entity,
    /// The object's last-seen shape fingerprint, to detect a shape change.
    pub shape: ShapeFingerprint,
    /// The scoped id of this object's parent (a linkset root or the avatar it is
    /// attached to); its own scoped id when it is a root (parent-local id 0).
    pub parent: ScopedObjectId,
    /// Whether this object is a root (has no parent object).
    pub is_root: bool,
    /// Whether this object's entity has been parented to its root entity yet (a
    /// child whose root has not arrived stays `false` until it does). For an
    /// attachment (see [`attachment_point`](Self::attachment_point)) this instead
    /// tracks whether it has been parented to its avatar's skeleton joint (P16.1)
    /// — or, for one worn on a HUD point, whether it has been *routed*: parented
    /// to the HUD screen or hidden as another avatar's (P35.1, terminal either
    /// way).
    pub parented: bool,
    /// The raw attachment-point id if this object is an attachment worn on an
    /// avatar (its `parent` is the avatar), else `None`. An attachment is parented
    /// to its avatar's skeleton joint rather than a linkset root, by
    /// `adopt_pending_attachments` (P16.1).
    pub attachment_point: Option<u8>,
    /// The inventory item this attachment was worn from — its `AttachItemID`
    /// name-value ([`Object::attachment_item_id`]) — or `None` when it is not an
    /// attachment, or the simulator named none.
    ///
    /// It is not always an inventory item: a **temporary** attachment (one a
    /// script attached) has none, and the simulator repeats the object's own id
    /// instead. That equality is the only thing that tells a temp attachment
    /// apart, and the RLV admission test is the one caller that needs to
    /// ([`crate::rlv::is_temp_attachment`]), so the raw id is kept here rather than a
    /// derived flag.
    ///
    /// Retained across an update that carries no name-values at all, and
    /// dropped the moment the object stops being an attachment — the reference
    /// re-reads it on attach and nulls it on detach, and never in between.
    pub attachment_item: Option<Uuid>,
    /// The object's owner (`owner_id` from the object update), which the wire
    /// carries only alongside an attached **sound** (`ObjectUpdate`'s `OwnerID`
    /// is the sound's owner). Otherwise it is nil — observed on OpenSim for
    /// every worn attachment — so it can never say whose attachment an object
    /// is. The wearer is the avatar object the attachment root hangs off
    /// ([`ObjectState::worn_attachment_of_item`]). Kept for the
    /// `SL_VIEWER_LOG_ATTACHMENT_BIND` diagnostic's attribution line.
    pub owner_id: AgentKey,
    /// The object's last-seen `PrimFlags` bitfield (the update's `UpdateFlags`),
    /// kept for the object context menu's enable gates
    /// ([`ObjectState::pick_summary`]): the agent-relative permission bits
    /// (you-owner, copy) and the touch-handler flag decide which pie slices are
    /// live for this object.
    pub update_flags: u32,
    /// The object's last-seen click action (`ClickAction`: `0` touch, `1`
    /// sit, `2` buy, `3` pay, `4` open, `5` play, `6` open media, `7` zoom,
    /// `8` disabled), kept for the double-click teleport's rule
    /// ([`ObjectPickSummary::picked_click_action`]).
    pub click_action: u8,
    /// The object's physical-material byte (`LL_MCODE_*`), kept for the build
    /// floater's material editor ([`ObjectState::edit_data`]).
    pub material: u8,
    /// The object's complete last-received extra parameters, kept so an
    /// `ObjectExtraParams` edit (the build floater's Features tab) can resend
    /// the **full** set — the message states the object's complete
    /// extra-parameter state, so a partial send would clear whatever it
    /// omitted (sculpt, animesh, render materials, …). Also a
    /// [`non_motion_blocks_changed`](Self::non_motion_blocks_changed) input.
    pub extra: ObjectExtraParams,
    /// The last-applied texture-animation block — a
    /// [`non_motion_blocks_changed`](Self::non_motion_blocks_changed) input,
    /// so a motion-only update skips the texture-animation refresh.
    pub texture_animation: Option<TextureAnimation>,
    /// The last-applied particle system (`llParticleSystem`) — a
    /// [`non_motion_blocks_changed`](Self::non_motion_blocks_changed) input,
    /// so an update that only starts, re-tunes or stops the emitter reaches
    /// the particle component.
    pub particles: Option<ParticleSystem>,
    /// The last-applied floating text (`llSetText`) — a
    /// [`non_motion_blocks_changed`](Self::non_motion_blocks_changed) input.
    pub text: String,
    /// The last-applied floating-text colour (alongside
    /// [`text`](Self::text)).
    pub text_color: [u8; 4],
    /// The per-face child entities carrying this object's geometry: one per
    /// non-empty [`PrimFace`](sl_client_bevy::PrimFace) for a plain prim or a
    /// sculpt, or one per non-empty submesh for a mesh object. Rebuilt on a shape
    /// change. Empty for an object not yet tessellated (a mesh or sculpt still
    /// waiting on its asset, or a non-rendered category).
    pub face_entities: Vec<Entity>,
    /// A plain prim's currently tessellated [`PrimLod`] (P21.3), compared against
    /// the driver's desired level to decide whether to re-tessellate. Meaningless
    /// (and left at [`PrimLod::FINEST`]) for a non-prim.
    ///
    /// The re-tessellation *inputs* are not here: a deferred build is machinery,
    /// and lives in the world's own `ObjectBuilds` component on the object entity.
    pub prim_lod: PrimLod,
    /// A tree's currently generated `TreeTier` (P26.2), compared against the
    /// driver's desired tier to decide whether to regenerate. Meaningless (and left
    /// at [`INITIAL_TREE_TIER`]) for a non-tree.
    pub tree_tier: TreeTier,
    /// Whether this object is an **animated object** (animesh) — its
    /// `ExtendedMesh` param carries the `ANIMATED_MESH_ENABLED` flag. Set on the
    /// linkset root; a worn animesh drives its own control-avatar skeleton, so its
    /// rig joint positions must NOT override the wearer's skeleton (R1), matching
    /// the reference viewer's `!vo->isAnimatedObject()` filter.
    pub animated: bool,
    /// The object's last-received raw `TextureEntry` bytes, retained so the build
    /// floater's Texture tab (`crate::edit_texture`) can read the current
    /// per-face placement and re-send a modified entry (`ObjectImage`). A
    /// non-empty full update overwrites it; a terse (motion-only) update, which
    /// carries no texture entry, leaves it untouched.
    pub texture_entry: Vec<u8>,
    /// The object's last-received legacy media URL, round-tripped on an
    /// `ObjectImage` send so a texture edit does not clear it (the wire message
    /// carries the whole media-URL field, so omitting it would blank it).
    pub media_url: Option<String>,
    /// The object's size along each axis, in Second Life metres, exactly as sent
    /// ([`Object::scale`]). The rendered scale rides the geometry holder's
    /// transform (in the Bevy frame), so the wire value is kept here for the
    /// consumers that reason in Second Life units — the avatar render-cost model
    /// (`crate::avatar_complexity`), whose triangle estimate is weighted by the
    /// prim's radius and whose surface-area trigger is in square metres.
    pub scale: Vec3,
    /// Whether the build floater echoed an edit into [`update_flags`],
    /// [`material`] or [`extra`] since the last update was applied
    /// ([`ObjectState::apply_local_flag_edit`] and its siblings). The echo
    /// makes the tracked values the edited ones, so the simulator's own echo
    /// of the edit compares equal to them — and without this the update would
    /// be taken for motion only and the scene's components (the light, the
    /// reflection probe, the physics marker…) would never learn of the edit.
    ///
    /// [`update_flags`]: Self::update_flags
    /// [`material`]: Self::material
    /// [`extra`]: Self::extra
    pub local_echo: bool,
}

impl TrackedObject {
    /// Whether any **non-motion** input of the known-object component refresh
    /// differs from the last applied update — the gate that lets a terse
    /// motion update (whose merged snapshot changes only the motion fields)
    /// skip the per-block component helpers and their no-op removes entirely.
    /// Compares exactly what those helpers read: the extra params (light /
    /// flexi / reflection probe / render materials), the particle system
    /// (a block of its own, not an extra param), the texture animation, the
    /// floating text, the update flags (the physics toggle among them), the
    /// material byte, and the linkset / attachment identity (which decides the
    /// HUD routing and root marker).
    #[must_use]
    pub fn non_motion_blocks_changed(
        &self,
        object: &Object,
        is_root: bool,
        parent: ScopedObjectId,
        attachment_point: Option<u8>,
    ) -> bool {
        self.local_echo
            || self.update_flags != object.update_flags
            || self.material != object.material
            || self.is_root != is_root
            || self.parent != parent
            || self.attachment_point != attachment_point
            || self.text != object.text
            || self.text_color != object.text_color
            || self.texture_animation != object.texture_animation
            || self.particles != object.particles
            || self.extra != object.extra
    }
}

/// How far up a parent chain `in_hud_attachment` walks before giving up. An
/// attachment's chain is short — object → (linkset root) → avatar — so this only
/// guards against a malformed (cyclic) parent link in the object stream.
pub const MAX_PARENT_WALK: usize = 8;

/// The rendered level of detail of a Linden tree (P26.2): one of the four
/// [`TreeLod`] branching-geometry tiers, or the far [`TreeTier::Billboard`]
/// imposter that stands in for the whole tree once it is small on screen. Selected
/// by the render-priority driver from the tree's on-screen size, mirroring the
/// reference viewer's `LLVOTree::mTrunkLOD` selection plus its billboard fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeTier {
    /// Procedural branch / leaf geometry at the given trunk level of detail.
    Lod(TreeLod),
    /// The distant crossed-quad billboard imposter (`tree_billboard_geometry`).
    Billboard,
}

/// The tree tier a new tree is first built at (P26.2), before the render-priority
/// driver has a camera to size it against — a mid branching level the driver
/// refines toward the tier the tree's on-screen size warrants, like a plain prim's
/// `INITIAL_MANAGED_PRIM_LOD`.
pub const INITIAL_TREE_TIER: TreeTier = TreeTier::Lod(TreeLod::High);

/// Viewer-side object bookkeeping: the entity and metadata for every in-world
/// object currently in the scene, keyed by scoped id.
///
/// The table itself is **private**, read through [`objects`](Self::objects) and
/// written through [`insert_tracked`](Self::insert_tracked),
/// [`tracked_mut`](Self::tracked_mut) and the removal methods. That is not
/// ceremony: an object's place in the hierarchy (its `parent`, whether it is a
/// root, the point it is worn on) is what the linkset queries walk, and a
/// caller that reached in and moved an object would leave those queries
/// answering from a stale picture.
#[derive(Debug, Resource, Default)]
pub struct ObjectState {
    /// Every tracked object, keyed by its scoped id.
    objects: HashMap<ScopedObjectId, TrackedObject>,
    /// The reverse of every tracked object's `parent` link: each non-root
    /// object filed under the object it hangs off, which is its linkset root
    /// for a child prim and the avatar object for a worn attachment root.
    ///
    /// Kept in step by the three write doors, and by nothing else — see
    /// [`child_of`]. A parent that is not (yet) tracked still gets an entry, so
    /// a linkset child that arrived before its root is waiting here when the
    /// root turns up.
    children: HashMap<ScopedObjectId, Vec<ScopedObjectId>>,
    /// The region the Bevy scene is currently anchored at (origin `<0,0,0>`), so
    /// a **root** object in a neighbour region is offset onto the right terrain
    /// (`object_transform`) and every root is re-based when this moves
    /// (`recenter_objects`). `None` until the first region is known; kept in
    /// lockstep with [`crate::TerrainState`]'s origin (both follow
    /// `SlIdentity`'s root handle).
    pub origin: Option<RegionHandle>,
    /// Objects whose faces are to be rebuilt by their next update even when it
    /// carries the texture entry they were built from — the texture they are
    /// *drawn* with changed (`@setcam_textures` came or went). Marked by
    /// [`mark_retexture`](Self::mark_retexture), consumed by
    /// [`take_retexture`](Self::take_retexture).
    retexture: HashSet<ScopedObjectId>,
}

impl ObjectState {
    /// Every tracked volume (a prim, sculpt or mesh — the reference's
    /// `LL_PCODE_VOLUME`, so no tree, grass or avatar) that is not (part of)
    /// an attachment and has faces drawn — what `@setcam_textures` draws with
    /// another texture — marked so its next update rebuilds its faces. Returns
    /// the marked ids, for the caller to have those updates re-emitted.
    pub fn mark_retexture_unworn(&mut self) -> Vec<ScopedObjectId> {
        let marked: Vec<ScopedObjectId> = self
            .objects
            .iter()
            .filter(|(scoped, tracked)| {
                tracked.shape.pcode() == pcode::PRIMITIVE
                    && !tracked.face_entities.is_empty()
                    && !self.is_worn(**scoped)
            })
            .map(|(scoped, _tracked)| *scoped)
            .collect();
        self.retexture.extend(marked.iter().copied());
        marked
    }

    /// Whether `scoped`'s next update is to rebuild its faces whatever it
    /// carries, clearing the mark.
    pub fn take_retexture(&mut self, scoped: ScopedObjectId) -> bool {
        self.retexture.remove(&scoped)
    }

    /// Whether tracked object `scoped` is (part of) an attachment, HUDs
    /// included: worn itself, or linked under a root that is.
    #[must_use]
    pub fn is_worn(&self, scoped: ScopedObjectId) -> bool {
        let mut current = scoped;
        for _ in 0..MAX_PARENT_WALK {
            let Some(tracked) = self.objects.get(&current) else {
                return false;
            };
            if tracked.attachment_point.is_some() {
                return true;
            }
            if tracked.is_root {
                return false;
            }
            current = tracked.parent;
        }
        false
    }

    /// Every tracked object, keyed by its scoped id — the read side of the
    /// table. Borrowed whole rather than wrapped, because the consumers of this
    /// resource read wildly different parts of a tracked object and a reading
    /// borrow cannot break anything.
    #[must_use]
    pub const fn objects(&self) -> &HashMap<ScopedObjectId, TrackedObject> {
        &self.objects
    }

    /// The scoped ids of every tracked object hanging directly off `parent`:
    /// the child prims of a linkset root, or the worn attachment roots of an
    /// avatar object. In the order they were tracked, which is why the callers
    /// that promise a stable order sort what they take.
    ///
    /// Empty for a leaf — and for an object this viewer does not track, which
    /// is **not** the same as having no children: a linkset child can arrive
    /// before its root, and is listed here against a parent that is still
    /// missing.
    #[must_use]
    pub fn children_of(&self, parent: &ScopedObjectId) -> &[ScopedObjectId] {
        self.children.get(parent).map_or(&[], Vec::as_slice)
    }

    /// Track `tracked` under `scoped`, returning whatever was tracked there
    /// before (normally nothing — the object ingest's respawn path is the one
    /// caller that replaces an entry).
    pub fn insert_tracked(
        &mut self,
        scoped: ScopedObjectId,
        tracked: TrackedObject,
    ) -> Option<TrackedObject> {
        let now = child_of(&tracked);
        let replaced = self.objects.insert(scoped, tracked);
        let before = replaced.as_ref().and_then(child_of);
        if before != now {
            reindex_child(&mut self.children, scoped, before, now);
        }
        replaced
    }

    /// The tracked object under `scoped`, mutably — the one way to change one
    /// from outside this module. The borrow re-files the object in the children
    /// index if it is used to move it (see [`TrackedObjectMut`]).
    pub fn tracked_mut(&mut self, scoped: &ScopedObjectId) -> Option<TrackedObjectMut<'_>> {
        let Self {
            objects, children, ..
        } = self;
        let tracked = objects.get_mut(scoped)?;
        Some(TrackedObjectMut {
            before: child_of(tracked),
            scoped: *scoped,
            tracked,
            children,
        })
    }

    /// Stop tracking `scoped`, taking it out of the children index with it.
    fn take_tracked(&mut self, scoped: ScopedObjectId) -> Option<TrackedObject> {
        let _marked = self.retexture.remove(&scoped);
        let removed = self.objects.remove(&scoped)?;
        if let Some(parent) = child_of(&removed) {
            unindex_child(&mut self.children, parent, scoped);
        }
        Some(removed)
    }

    /// Despawn **every** tracked object entity (and its faces) and forget them —
    /// the object half of the scene-mirror purge a **fresh-circuit** teleport
    /// needs. The session cleared its object cache with no per-object
    /// `KillObject`, so the incremental [`remove_object`](Self::remove_object) path
    /// never fires;
    /// without this the old region's objects linger forever, at offsets that no
    /// longer correspond to any connected region
    /// ([`Event::RegionChanged`](sl_client_bevy::SlSessionEvent)'s `world_reset`).
    ///
    /// The own avatar's **object** entity is purged along with the rest — it is
    /// only a position-only mirror; the agent's *visible body* is kept across the
    /// purge by [`crate::AvatarState::purge`] (keyed
    /// by agent, so it does not flash), and the destination re-streams the object
    /// entity. Keeping it here would instead strand it as a ghost dot at the spot
    /// we left, because the same avatar is streamed by *every* connected region so
    /// no single copy is authoritative.
    ///
    /// Also drops the origin anchor so `recenter_objects` re-anchors on the
    /// destination without a spurious re-base shift.
    ///
    /// The purged objects' deferred builds go with the entities this despawns —
    /// they are the world's own `ObjectBuilds` component on each of them.
    pub fn purge(&mut self, commands: &mut Commands) {
        for tracked in self.objects.values() {
            // Bevy's hierarchy despawn takes the geometry holder + parented
            // linkset children; `try_despawn` tolerates an entity a parent already
            // reaped. A rigged mesh's faces hang off the avatar body root, so
            // despawn them explicitly (a no-op for a static mesh).
            commands.entity(tracked.entity).try_despawn();
            despawn_prim_faces(&tracked.face_entities, commands);
        }
        self.objects.clear();
        self.children.clear();
        self.retexture.clear();
        self.origin = None;
    }

    /// Despawn the entity for `scoped` and every tracked descendant, dropping them
    /// all from the map. Bevy's hierarchy despawns the entity's parented children
    /// with it; any tracked-but-not-yet-parented descendants are despawned
    /// explicitly so a lingering child update can never touch a dead entity.
    /// When another copy of the same object is tracked (an object handed over
    /// to a neighbour region), its children go to that copy instead, and only
    /// `scoped` itself is dropped (`hand_children_to_another_copy`).
    ///
    /// Returns every region-scoped id it dropped (the root first, then its
    /// descendants) — the removal's full extent, which the caller both records as
    /// suppressed on the derender path (`crate::derender`: those ids are the only
    /// handle left on objects the simulator has already streamed and will not send
    /// again, so they are what a later un-derender re-fetches). Each removed
    /// object's deferred builds go with its entity — they are a component on it.
    /// Empty when `scoped` was not tracked.
    pub fn remove_object(
        &mut self,
        scoped: ScopedObjectId,
        commands: &mut Commands,
    ) -> Vec<ScopedObjectId> {
        self.hand_children_to_another_copy(scoped, commands);
        let Some(removed) = self.take_tracked(scoped) else {
            return Vec::new();
        };
        // Bevy despawns the parented sub-hierarchy together with the root entity.
        // `try_despawn` because this entity may already be dead — a linkset child or
        // attachment can be taken by its parent's hierarchy despawn before its own
        // `KillObject` arrives here (the same race
        // [`drop_stale_tracked_entity`](Self::drop_stale_tracked_entity) guards on the
        // update path), and a plain `despawn` on it would itself warn.
        commands.entity(removed.entity).try_despawn();
        // A rigged mesh's skinned faces hang off the *avatar body root*, not this
        // object entity (P17.2), so Bevy's hierarchy despawn above does not take them —
        // despawn them explicitly (a no-op for a static mesh's faces, already gone with
        // their object entity).
        despawn_prim_faces(&removed.face_entities, commands);
        // Drop tracked descendants; despawn any that were still waiting to be
        // parented (Bevy did not despawn those with the root), and their faces.
        // Collected before they are dropped, since the walk follows the child
        // index down from `scoped` — whose own entry survives the removal above
        // (that only unfiled it from *its* parent).
        let mut dropped = vec![scoped];
        for descendant in self.tracked_descendants(scoped) {
            if let Some(entry) = self.take_tracked(descendant) {
                despawn_prim_faces(&entry.face_entities, commands);
                if !entry.parented {
                    commands.entity(entry.entity).try_despawn();
                }
                dropped.push(descendant);
            }
        }
        dropped
    }

    /// Before the copy `scoped` goes, move what hangs off it to another tracked
    /// copy of the same object, if there is one: one another region streams
    /// (a circuit holds one object per key).
    ///
    /// An object handed over to a neighbour region — a vehicle crossing a
    /// border — is announced under the region entered's id before the copy
    /// left behind is retired, while what hangs off it (the riders, and what
    /// they wear) is re-sent under the new ids only a moment later, on OpenSim
    /// after the crossing itself. Taken down with the old copy, the riders'
    /// attachments would vanish for that moment. The reference viewer keeps
    /// one object per key and moves it to the region entered
    /// (`LLViewerObjectList::processObjectUpdate`), so its children never
    /// leave it; this does the same for the children. Each keeps its own id,
    /// and its parent-relative pose is as good under the new copy, which is
    /// the same object, until its own re-send retires it.
    ///
    /// A child parented to the old copy's entity is parented to the new
    /// one's; a worn attachment hangs off its wearer's skeleton, not the
    /// avatar's object entity, so it is only re-filed.
    fn hand_children_to_another_copy(&mut self, scoped: ScopedObjectId, commands: &mut Commands) {
        let children = self.children_of(&scoped).to_vec();
        if children.is_empty() {
            return;
        }
        let Some(key) = self.objects.get(&scoped).map(|tracked| tracked.full_key) else {
            return;
        };
        let Some((heir, heir_entity)) = self
            .objects
            .iter()
            .find(|(other, tracked)| other.circuit != scoped.circuit && tracked.full_key == key)
            .map(|(other, tracked)| (*other, tracked.entity))
        else {
            return;
        };
        debug!(
            "{key} handed over from {scoped} to {heir}: {} child object(s) go with it",
            children.len()
        );
        for child in children {
            let Some(mut tracked) = self.tracked_mut(&child) else {
                continue;
            };
            tracked.parent = heir;
            if tracked.parented && tracked.attachment_point.is_none() {
                commands.entity(tracked.entity).insert(ChildOf(heir_entity));
            }
        }
    }

    /// The scoped ids of every tracked transitive descendant of `root`
    /// (children, grandchildren, …), read off the children index rather than
    /// rescanned out of the object table per frontier node — which is what made
    /// removing a D-prim linkset cost O(D x N) over an N-object region.
    ///
    /// Breadth-first, each level in region-local id order, so a removal reports
    /// the same extent twice running. The visited set is not decoration: a
    /// malformed parent link that names an ancestor would otherwise walk the
    /// cycle forever, which the old rescan did too.
    fn tracked_descendants(&self, root: ScopedObjectId) -> Vec<ScopedObjectId> {
        let mut descendants = Vec::new();
        let mut seen: HashSet<ScopedObjectId> = HashSet::from([root]);
        let mut frontier = vec![root];
        while let Some(parent) = frontier.pop() {
            let mut children = self.children_of(&parent).to_vec();
            children.sort_by_key(|scoped| scoped.id);
            for child in children {
                if seen.insert(child) {
                    descendants.push(child);
                    frontier.push(child);
                }
            }
        }
        descendants
    }

    /// Drop the tracked object under `scoped` when its entity has been despawned out
    /// from under the map — a linkset child or worn attachment that Bevy's recursive
    /// despawn took with its parent (a removed linkset root, or a departed avatar whose
    /// skeleton-joint node it hangs off), with no
    /// [`remove_object`](Self::remove_object) to clean the entry.
    ///
    /// `is_alive` reports whether an entity is still spawned (in the viewer,
    /// `Commands::get_entity(..).is_ok()`). A live entity is left untouched — this never
    /// drops an object still on screen, so no live transform / material write is lost.
    /// Returns the dropped entity when a stale entry was removed, else `None`; the
    /// caller then also forgets the object's deferred builds.
    pub fn drop_stale_tracked_entity(
        &mut self,
        scoped: ScopedObjectId,
        mut is_alive: impl FnMut(Entity) -> bool,
    ) -> Option<Entity> {
        let entity = self.objects.get(&scoped)?.entity;
        if is_alive(entity) {
            return None;
        }
        let _stale = self.take_tracked(scoped);
        Some(entity)
    }

    /// The region the Bevy scene is currently anchored at (scene origin), or
    /// [`None`] before the first root region streams. In-world sounds
    /// (`viewer-in-world-sounds`) need it to place a `SoundTrigger`'s
    /// region-local position into absolute scene space
    /// (`region_offset_bevy`).
    #[must_use]
    pub const fn origin(&self) -> Option<RegionHandle> {
        self.origin
    }

    /// The full (grid-wide) [`ObjectKey`] of a tracked object, looked up by its
    /// region-scoped id. Used by the physics module (P31.3) to translate a pushed
    /// `ObjectPhysicsProperties` event — which keys by [`ScopedObjectId`] — onto the
    /// same [`ObjectKey`] the `GetObjectPhysicsData` capability reply uses.
    #[must_use]
    pub fn full_key(&self, scoped: &ScopedObjectId) -> Option<ObjectKey> {
        self.objects.get(scoped).map(|tracked| tracked.full_key)
    }

    /// The entity of the object with region-scoped id `scoped`, or [`None`] if
    /// this viewer does not track it. Used by the object-selection core
    /// (`viewer-object-selection-core`) to resolve a simulator-forced selection
    /// (`ForceObjectSelect`) onto scene entities.
    #[must_use]
    pub fn entity_by_scoped(&self, scoped: &ScopedObjectId) -> Option<Entity> {
        self.objects.get(scoped).map(|tracked| tracked.entity)
    }

    /// The geometry-holder child entity of the object with region-scoped id
    /// `scoped` — the entity carrying the object's Second Life scale — or
    /// [`None`] if untracked. The transform gizmos (`viewer-transform-gizmos`)
    /// write a live scale edit there so the resize shows before the simulator
    /// echoes it.
    #[must_use]
    pub fn geometry_of(&self, scoped: &ScopedObjectId) -> Option<Entity> {
        self.objects.get(scoped).map(|tracked| tracked.geometry)
    }

    /// The **parent object's** entity of the linked part with region-scoped id
    /// `scoped`, or [`None`] for a root / attachment / untracked parent. The
    /// transform gizmos fold a linked part's world-space edit back into its
    /// parent's frame through this entity's global transform.
    #[must_use]
    pub fn parent_entity_of(&self, scoped: &ScopedObjectId) -> Option<Entity> {
        let tracked = self.objects.get(scoped)?;
        if tracked.is_root || tracked.attachment_point.is_some() {
            return None;
        }
        self.objects
            .get(&tracked.parent)
            .map(|parent| parent.entity)
    }

    /// Every prim of the in-world linkset rooted at `root`: the root itself
    /// first, then every tracked child prim whose parent is it in a **stable**
    /// order (by region-local id — attachments excluded, as they hang off an
    /// avatar, not a linkset root). An untracked or non-root `root` yields the
    /// object alone if present, else nothing.
    ///
    /// Second Life linksets are one level deep — a child's parent is always the
    /// linkset root — so the root's entry in the children index is the whole
    /// set, and this costs the linkset's own size rather than the region's.
    /// The child order is the local-id sort, not the simulator's true link
    /// order (the wire carries no per-child link position; even the reference
    /// notes its child order "is not always the same as sim's idea of link
    /// order"), but it is stable frame to frame, which the prim-navigation
    /// buttons (`crate::edit_tool`) and link-number read-out rely on.
    ///
    /// Used by prim unlinking (`viewer-prim-linking`): a whole-linkset unlink
    /// sends an `ObjectDelink` naming **every** prim of the set
    /// (`SEND_INDIVIDUALS`) to break it fully apart; naming only the root would
    /// leave the simulator re-linking the orphaned children into a new set
    /// (OpenSim's `SceneGraph::DelinkObjects`).
    #[must_use]
    pub fn linkset_members(&self, root: &ScopedObjectId) -> Vec<ScopedObjectId> {
        let mut members = Vec::new();
        if !self.objects.contains_key(root) {
            return members;
        }
        members.push(*root);
        let mut children: Vec<ScopedObjectId> = self
            .children_of(root)
            .iter()
            .filter(|scoped| {
                // An object that named itself as its parent without claiming to
                // be a root would otherwise be listed as its own child.
                *scoped != root
                    && self.objects.get(scoped).is_some_and(|tracked| {
                        // A worn attachment hangs off the avatar, and is filed
                        // here under it like any other child.
                        tracked.attachment_point.is_none()
                    })
            })
            .copied()
            .collect();
        children.sort_by_key(|scoped| scoped.id);
        members.extend(children);
        members
    }

    /// The scoped id of the linkset **root** that the object `scoped` belongs to
    /// — the object itself when it is a root, its parent when it is a linked
    /// child, or `None` when untracked or a worn attachment. The edit surfaces
    /// resolve a picked linked part back to its linkset this way.
    #[must_use]
    pub fn linkset_root_of(&self, scoped: &ScopedObjectId) -> Option<ScopedObjectId> {
        let tracked = self.objects.get(scoped)?;
        if tracked.attachment_point.is_some() {
            return None;
        }
        if tracked.is_root {
            Some(*scoped)
        } else {
            Some(tracked.parent)
        }
    }

    /// Whether `scoped` heads its linkset: a free-standing root, or the root of a
    /// worn attachment (whose parent is the avatar, not a prim). The reference's
    /// `getRootEdit() == this`, which gates what only a linkset as a whole can
    /// be — an animated object.
    #[must_use]
    pub fn heads_linkset(&self, scoped: &ScopedObjectId) -> bool {
        self.objects
            .get(scoped)
            .is_some_and(|tracked| tracked.is_root || tracked.attachment_point.is_some())
    }

    /// How many animated attachments the avatar wearing the attachment root
    /// `root` has on — HUD attachments included, as the reference's
    /// `getNumAnimatedObjectAttachments` counts every attachment point — or
    /// `None` when `root` is not a worn attachment root.
    #[must_use]
    pub fn animated_attachments_beside(&self, root: &ScopedObjectId) -> Option<usize> {
        let tracked = self.objects.get(root)?;
        tracked.attachment_point?;
        let wearer = tracked.parent;
        Some(
            self.objects
                .values()
                .filter(|other| {
                    other.attachment_point.is_some() && other.parent == wearer && other.animated
                })
                .count(),
        )
    }

    /// The number of prims in the linkset rooted at `root` — the reference's
    /// per-linkset prim count. Drives the link-limit guard
    /// (`viewer-prim-linking`): a Second Life linkset may hold at most 255
    /// children, so the summed prim count of a link operation is capped.
    #[must_use]
    pub fn linkset_prim_count(&self, root: &ScopedObjectId) -> usize {
        self.linkset_members(root).len()
    }

    /// The region-scoped ids of every tracked object whose persistent id is `id`
    /// — normally one, but an object streamed by two connected regions has one
    /// per circuit. The derender path (`viewer-derender-blacklist`) uses it to
    /// despawn what a fresh blacklist entry names: it knows the target's full
    /// id, not its (transient) region-scoped one.
    ///
    /// A scan, like [`entity_of`](Self::entity_of), and run only per derender —
    /// never per frame.
    #[must_use]
    pub fn scoped_by_full_id(&self, id: Uuid) -> Vec<ScopedObjectId> {
        self.objects
            .iter()
            .filter(|(_scoped, tracked)| tracked.full_key.uuid() == id)
            .map(|(scoped, _tracked)| *scoped)
            .collect()
    }

    /// The entity of the object with grid-wide key `key`, or [`None`] if this viewer does
    /// not have it. The reverse of [`full_key`](Self::full_key), used by the point-at
    /// receive path (P31.15) to resolve another avatar's point-at effect — whose target is
    /// named by its full key — against the target object's current transform.
    ///
    /// Objects are keyed by their region-scoped id, so this is a scan; it runs only per
    /// received effect (a handful a second at most), not per frame.
    #[must_use]
    pub fn entity_of(&self, key: ObjectKey) -> Option<Entity> {
        self.objects
            .values()
            .find(|tracked| tracked.full_key == key)
            .map(|tracked| tracked.entity)
    }

    /// The region-scoped ids of the tracked objects whose full [`ObjectKey`] is
    /// in `keys`, in one pass over the object table. The bulk counterpart of
    /// [`entity_of`](Self::entity_of), for the animesh drivers (P29.2): an
    /// `ObjectAnimation` names the linkset **part** holding the animations by
    /// full key, and every signalled part must resolve each frame — a per-key
    /// scan would be quadratic.
    #[must_use]
    pub fn scoped_by_full_keys(
        &self,
        keys: &HashSet<ObjectKey>,
    ) -> HashMap<ObjectKey, ScopedObjectId> {
        if keys.is_empty() {
            return HashMap::new();
        }
        self.objects
            .iter()
            .filter(|(_scoped, tracked)| keys.contains(&tracked.full_key))
            .map(|(&scoped, tracked)| (tracked.full_key, scoped))
            .collect()
    }

    /// Everything the object context menu needs to know about a picked object
    /// (`crate::object_menu`), resolved by walking the linkset parent chain up
    /// to its root: the picked prim itself (the touch / sit target), the linkset
    /// root (the derez target — take / delete / return act on roots), the
    /// combined permission flags, and whether the chain is a worn attachment
    /// (which gets an attachment pie — `crate::attachment_menu` — rather than
    /// the object one).
    ///
    /// The flags are the **union** of the picked prim's and the root's, because
    /// the agent-relative bits (you-owner, copy) ride the root while the
    /// touch-handler flag can sit on either. For an attachment the walk stops at
    /// the **attachment root** (the object carrying the attachment point), whose
    /// parent is the avatar wearing it — surfaced as
    /// [`wearer`](ObjectPickSummary::wearer) so the attachment pies can decide
    /// self vs other. The walk is bounded like `in_hud_attachment`'s, against
    /// a malformed (cyclic) parent link.
    #[must_use]
    pub fn pick_summary(&self, scoped: ScopedObjectId) -> Option<ObjectPickSummary> {
        let picked = self.objects.get(&scoped)?;
        let mut root_scoped = scoped;
        let mut root = picked;
        let mut attachment = picked.attachment_point.is_some();
        for _step in 0..MAX_PARENT_WALK {
            if root.is_root || attachment {
                break;
            }
            let next = root.parent;
            let Some(parent) = self.objects.get(&next) else {
                break;
            };
            root_scoped = next;
            root = parent;
            attachment = root.attachment_point.is_some();
        }
        Some(ObjectPickSummary {
            picked_scoped: scoped,
            picked_full: picked.full_key,
            root_scoped,
            root_full: root.full_key,
            flags: picked.update_flags | root.update_flags,
            root_flags: root.update_flags,
            picked_click_action: picked.click_action,
            root_click_action: root.click_action,
            attachment,
            wearer: attachment.then_some(root.parent),
        })
    }

    /// The per-face child entities of the object with grid-wide key `key`, or
    /// `None` if the object is unknown (or not yet tessellated). Used by the
    /// media-on-a-prim driver (`crate::media_prim`) to find the face entity a
    /// The per-face child entities carrying `scoped`'s geometry, or an empty
    /// slice if it is untracked or not yet tessellated.
    ///
    /// A **rigged** attachment's faces are parented to the wearer's body root
    /// rather than to the object entity, so hiding the object alone does not hide
    /// them — the jelly render (`crate::avatar_complexity`) needs the faces
    /// themselves.
    #[must_use]
    pub fn face_entities_of(&self, scoped: &ScopedObjectId) -> &[Entity] {
        self.objects
            .get(scoped)
            .map_or(&[], |tracked| &tracked.face_entities)
    }

    /// The per-face child entities of the object with grid-wide key `key`, or
    /// `None` if the object is unknown (or not yet tessellated). Used by the
    /// media-on-a-prim driver (`crate::media_prim`) to find the face entity a
    /// media surface's texture goes onto. A scan like [`entity_of`](Self::entity_of),
    /// run only when media data changes — not per frame.
    #[must_use]
    pub fn face_entities_by_key(&self, key: ObjectKey) -> Option<&[Entity]> {
        self.objects
            .values()
            .find(|tracked| tracked.full_key == key)
            .map(|tracked| tracked.face_entities.as_slice())
    }

    /// The `UpdateFlags` bits of the object with grid-wide key `key` (its own,
    /// not OR-ed with its root's), or `None` if unknown. The media permission
    /// check reads the you-owner bit from these.
    #[must_use]
    pub fn update_flags_by_key(&self, key: ObjectKey) -> Option<u32> {
        self.objects
            .values()
            .find(|tracked| tracked.full_key == key)
            .map(|tracked| tracked.update_flags)
    }

    /// The agent-relative `UpdateFlags` of `scoped` — its own bits OR-ed with its
    /// linkset **root's** (the agent-relative modify / move / copy / you-owner
    /// bits ride the root, exactly as [`pick_summary`](Self::pick_summary) reads
    /// them), or `None` if untracked. The simulator computes these for *this*
    /// agent (OpenSim's `GenerateClientFlags`), so they already fold in owner /
    /// group / everyone permissions and the object's "anyone can move" flag —
    /// the same signal the reference viewer's `permModify` / `permMove` read.
    #[must_use]
    pub fn agent_flags(&self, scoped: &ScopedObjectId) -> Option<u32> {
        let picked = self.objects.get(scoped)?;
        let mut flags = picked.update_flags;
        let mut attachment = picked.attachment_point.is_some();
        let mut current = picked;
        for _step in 0..MAX_PARENT_WALK {
            if current.is_root || attachment {
                break;
            }
            let Some(parent) = self.objects.get(&current.parent) else {
                break;
            };
            current = parent;
            flags |= current.update_flags;
            attachment = current.attachment_point.is_some();
        }
        Some(flags)
    }

    /// Whether this agent may **modify** `scoped` (shape / scale / texture /
    /// material / name / flags) — the `FLAGS_OBJECT_MODIFY` bit. An untracked
    /// object reads modifiable (optimistic: the simulator arbitrates), so a
    /// transient tracking gap never wrongly greys a control.
    #[must_use]
    pub fn agent_can_modify(&self, scoped: &ScopedObjectId) -> bool {
        self.agent_flags(scoped)
            .is_none_or(|flags| flags & FLAGS_OBJECT_MODIFY != 0)
    }

    /// Whether this agent may **move** `scoped` (position / rotation) — modify
    /// permission, or the `FLAGS_OBJECT_MOVE` bit the simulator sets for the
    /// owner and for an "anyone can move" object. Untracked reads movable.
    #[must_use]
    pub fn agent_can_move(&self, scoped: &ScopedObjectId) -> bool {
        self.agent_flags(scoped)
            .is_none_or(|flags| flags & (FLAGS_OBJECT_MODIFY | FLAGS_OBJECT_MOVE) != 0)
    }

    /// Whether this agent may **copy** `scoped` — the `FLAGS_OBJECT_COPY` bit.
    /// Untracked reads copyable.
    #[must_use]
    pub fn agent_can_copy(&self, scoped: &ScopedObjectId) -> bool {
        self.agent_flags(scoped)
            .is_none_or(|flags| flags & FLAGS_OBJECT_COPY != 0)
    }

    /// Whether this agent **owns** `scoped` — the `FLAGS_OBJECT_YOU_OWNER` bit
    /// (the reference viewer's `permYouOwner`). Unlike the modify / move / copy
    /// helpers this is **not** optimistic: an untracked object reads *not owned*,
    /// because ownership is a positive grant that gates owner-only affordances
    /// (the contents rename / remove menu items), where a wrong "yes" would offer
    /// an action the simulator then refuses.
    #[must_use]
    pub fn agent_owns(&self, scoped: &ScopedObjectId) -> bool {
        self.agent_flags(scoped)
            .is_some_and(|flags| flags & FLAGS_OBJECT_YOU_OWNER != 0)
    }

    /// Whether `scoped` lets **anyone** add inventory to its contents — the
    /// `FLAGS_ALLOW_INVENTORY_DROP` bit (the reference's `flagAllowInventoryAdd`),
    /// the one exception to needing modify on the object to drop an item in.
    /// Untracked reads *false* (the drop still needs modify then).
    #[must_use]
    pub fn agent_allows_inventory_drop(&self, scoped: &ScopedObjectId) -> bool {
        self.agent_flags(scoped)
            .is_some_and(|flags| flags & FLAGS_ALLOW_INVENTORY_DROP != 0)
    }

    /// Locally echo an edited `PrimFlags` bit (the build floater's
    /// physical / temporary / phantom toggles) so the checkbox flips
    /// immediately; the simulator's own `ObjectUpdate` echo confirms (or
    /// reverts) it. Display-only: the physics / render systems re-sync from
    /// the echoed update, not from this ([`TrackedObject::local_echo`]).
    pub fn apply_local_flag_edit(&mut self, scoped: &ScopedObjectId, bit: u32, on: bool) {
        if let Some(tracked) = self.objects.get_mut(scoped) {
            tracked.local_echo = true;
            if on {
                tracked.update_flags |= bit;
            } else {
                tracked.update_flags &= !bit;
            }
        }
    }

    /// Locally echo an edited material byte (the build floater's material
    /// cycle); display-only, confirmed by the simulator's echo.
    pub fn apply_local_material_edit(&mut self, scoped: &ScopedObjectId, material: u8) {
        if let Some(tracked) = self.objects.get_mut(scoped) {
            tracked.local_echo = true;
            tracked.material = material;
        }
    }

    /// Locally echo an edited click action (the build floater's "Click to:"
    /// combo). Second Life answers the edit with a full `ObjectUpdate` that
    /// carries the same value, but OpenSim stores it and tells nobody, so
    /// without the echo the floater and a left click would read the old action
    /// until something else made the region send the object again. No renderer
    /// reads the action, so the update that does come needs no re-sync.
    pub fn apply_local_click_action_edit(&mut self, scoped: &ScopedObjectId, click_action: u8) {
        if let Some(tracked) = self.objects.get_mut(scoped) {
            tracked.click_action = click_action;
        }
    }

    /// Locally echo an edited extra-parameter set (the build floater's flexi /
    /// light editors) so the Features tab reflects the send immediately;
    /// display-only — the renderers' components re-sync from the simulator's
    /// echoed update ([`TrackedObject::local_echo`]), and the shape fingerprint
    /// is deliberately untouched so that echo still triggers the
    /// re-tessellation it needs.
    pub fn apply_local_extra_edit(&mut self, scoped: &ScopedObjectId, extra: ObjectExtraParams) {
        if let Some(tracked) = self.objects.get_mut(scoped) {
            tracked.local_echo = true;
            tracked.extra = extra;
        }
    }

    /// Everything the build floater's parameter tabs
    /// (`viewer-prim-parameter-editing`) read for one selected object: its
    /// object class, quantized shape, material byte, `PrimFlags` bits, and its
    /// complete extra parameters (borrowed — clone only what an edit resends).
    #[must_use]
    pub fn edit_data(&self, scoped: &ScopedObjectId) -> Option<ObjectEditData<'_>> {
        self.objects.get(scoped).map(|tracked| ObjectEditData {
            pcode: tracked.shape.pcode,
            shape: tracked.shape.shape,
            material: tracked.material,
            update_flags: tracked.update_flags,
            click_action: tracked.click_action,
            extra: &tracked.extra,
            scale: tracked.scale,
        })
    }

    /// The object's last-received raw `TextureEntry` bytes, for the Texture-tab
    /// editor (`crate::edit_texture`) to decode the current per-face placement
    /// and re-send a modified entry. `None` if untracked, an empty slice if the
    /// object has not carried a texture entry yet.
    #[must_use]
    pub fn texture_entry_of(&self, scoped: &ScopedObjectId) -> Option<&[u8]> {
        self.objects
            .get(scoped)
            .map(|tracked| tracked.texture_entry.as_slice())
    }

    /// The object's last-received legacy media URL, round-tripped on an
    /// `ObjectImage` send so a Texture-tab edit does not clear it.
    #[must_use]
    pub fn media_url_of(&self, scoped: &ScopedObjectId) -> Option<String> {
        self.objects
            .get(scoped)
            .and_then(|tracked| tracked.media_url.clone())
    }

    /// Every tracked in-world (non-attachment) prim for the minimap's object
    /// layer: its entity (for the transform), its own `PrimFlags` bits, and its
    /// root's flags OR-ed in (the agent-relative you-owner / group-owned bits
    /// ride the root, exactly as [`pick_summary`](Self::pick_summary) reads
    /// them). Worn objects — anything whose parent walk reaches an attachment
    /// point — are excluded, as the reference's map membership excludes them.
    ///
    /// **Avatars** (`pcode` 47) are excluded too: an avatar belongs on the minimap
    /// *avatar* layer (drawn from [`crate::AvatarState`],
    /// deduplicated by agent), not the object layer. The same avatar is streamed
    /// as a separate object by *every* connected region (root and each neighbour
    /// child circuit), so admitting them here would plot one object dot per region
    /// — and leave a ghost dot at a region left behind whose copy has not been
    /// reaped (viewer-crossing-stale-minimap-self-dot).
    #[must_use]
    pub fn minimap_objects(&self) -> Vec<(Entity, u32)> {
        let mut out = Vec::with_capacity(self.objects.len());
        for tracked in self.objects.values() {
            if tracked.shape.pcode == pcode::AVATAR {
                continue;
            }
            let mut flags = tracked.update_flags;
            let mut attachment = tracked.attachment_point.is_some();
            let mut current = tracked;
            for _step in 0..MAX_PARENT_WALK {
                if current.is_root || attachment {
                    break;
                }
                let Some(parent) = self.objects.get(&current.parent) else {
                    break;
                };
                current = parent;
                flags |= current.update_flags;
                attachment = current.attachment_point.is_some();
            }
            if attachment {
                continue;
            }
            out.push((tracked.entity, flags));
        }
        out
    }

    /// The facts the static collider index (`crate::physics::build_static_colliders`)
    /// needs about one tracked prim, keyed by its scoped id, or `None` if the prim
    /// is not tracked. Reads the wire-side state the resource already holds so the
    /// collider builder does not need its own per-entity component mirror.
    #[must_use]
    pub fn static_collider_facts(&self, scoped: &ScopedObjectId) -> Option<StaticColliderFacts> {
        let tracked = self.objects.get(scoped)?;
        Some(StaticColliderFacts {
            full_key: tracked.full_key,
            phantom: tracked.update_flags & FLAGS_PHANTOM != 0,
            // A mesh prim's collider comes from its uploaded physics shape; a plain
            // prim / sculpt from its tessellated geometry (mesh key `None`).
            mesh: match tracked.extra.sculpt.map(|sculpt| sculpt.texture) {
                Some(SculptOrMeshKey::Mesh(key)) => Some(key),
                _other => None,
            },
            // A flexi prim's geometry is baked in absolute metres (its holder
            // applies no scale — see [`holder_transform`]), so scaling it by the
            // object scale would be wrong; the collider builder skips it (it is also
            // phantom, so nothing collides with it anyway).
            flexi: tracked.extra.flexible.is_some(),
        })
    }

    /// Every tracked **worn attachment root**, grouped by the scoped id of the
    /// avatar object wearing it — the index the avatar render-cost model walks
    /// (`viewer-avatar-complexity-limit`).
    ///
    /// Only an attachment *root* carries an attachment point, so this is exactly
    /// the set of worn linksets; each one's prims come from
    /// [`linkset_members`](Self::linkset_members). **HUD attachments are
    /// excluded**: they hang off your own screen, are drawn for nobody else, and
    /// the reference likewise leaves them out of the wearer's complexity
    /// (`!attached_object->isHUDAttachment()`).
    #[must_use]
    pub fn attachment_roots_by_wearer(&self) -> HashMap<ScopedObjectId, Vec<ScopedObjectId>> {
        let mut worn: HashMap<ScopedObjectId, Vec<ScopedObjectId>> = HashMap::new();
        for (scoped, tracked) in &self.objects {
            let Some(point) = tracked.attachment_point else {
                continue;
            };
            if is_hud_point(point) {
                continue;
            }
            worn.entry(tracked.parent).or_default().push(*scoped);
        }
        worn
    }

    /// The scoped id of the **avatar object** that tracked object `scoped` is
    /// worn on — walking up the linkset to the attachment root and taking its
    /// parent — or `None` when it is not (part of) a worn, non-HUD attachment.
    ///
    /// The render-cost model marks a wearer's score stale from any object event
    /// in their attachments, and only the attachment *root* names the avatar, so
    /// a linked child prim has to be chased up to it. The walk is bounded exactly
    /// like `in_hud_attachment`'s, against a malformed parent cycle.
    #[must_use]
    pub fn wearer_of(&self, scoped: ScopedObjectId) -> Option<ScopedObjectId> {
        let mut current = scoped;
        for _ in 0..MAX_PARENT_WALK {
            let tracked = self.objects.get(&current)?;
            if let Some(point) = tracked.attachment_point {
                return (!is_hud_point(point)).then_some(tracked.parent);
            }
            if tracked.is_root {
                return None;
            }
            current = tracked.parent;
        }
        None
    }

    /// The attachment root `wearer` wears from inventory item `item` — the one
    /// whose `AttachItemID` names the item — or `None` while that item is not
    /// worn by them (or its object has not streamed in yet). The reference's
    /// `LLVOAvatarSelf::getWornAttachment`, the bridge from an inventory row to
    /// the object it put on the body.
    ///
    /// Matched on the wearer as well as the item: an item id is the owner's, but
    /// nothing stops a simulator from echoing one on another avatar's attachment,
    /// and an inventory action must only ever reach one's own. The wearer is
    /// the avatar object the attachment root hangs off, resolved through
    /// `avatars` — the test the HUD routing makes — and not the update's
    /// [`owner_id`](TrackedObject::owner_id), which the wire leaves nil.
    #[must_use]
    pub fn worn_attachment_of_item(
        &self,
        avatars: &AvatarState,
        wearer: AgentKey,
        item: Uuid,
    ) -> Option<(ScopedObjectId, &TrackedObject)> {
        self.objects
            .iter()
            .find(|(_scoped, tracked)| {
                tracked.attachment_point.is_some()
                    && tracked.attachment_item == Some(item)
                    && avatars.agent_of(tracked.parent) == Some(wearer)
            })
            .map(|(scoped, tracked)| (*scoped, tracked))
    }

    /// Every inventory-worn attachment on `wearer`'s avatar: each attachment
    /// root's `AttachItemID`, with the avatar object it hangs off. What the
    /// reference's `isWearingAttachment` reads — the objects actually on the
    /// body, not what was asked for.
    ///
    /// A **temporary** attachment (one a script attached, whose `AttachItemID`
    /// repeats its own id) names no inventory item and is left out, as is an
    /// attachment whose simulator named no item at all.
    pub fn inventory_attachments_worn_by<'state>(
        &'state self,
        avatars: &'state AvatarState,
        wearer: AgentKey,
    ) -> impl Iterator<Item = (Uuid, ScopedObjectId)> + 'state {
        self.objects.values().filter_map(move |tracked| {
            let item = tracked.attachment_item?;
            (tracked.attachment_point.is_some()
                && item != tracked.full_key.uuid()
                && avatars.agent_of(tracked.parent) == Some(wearer))
            .then_some((item, tracked.parent))
        })
    }

    /// How many objects `wearer`'s avatar wears: every attachment root hanging
    /// off it, HUDs and temporary attachments included. The reference's
    /// `LLVOAvatar::getNumAttachments`, which counts the objects on each point,
    /// what `canAttachMoreObjects` holds against the attachment limit.
    #[must_use]
    pub fn attachment_count_of(&self, avatars: &AvatarState, wearer: AgentKey) -> usize {
        self.attachments_worn_by(avatars, wearer).count()
    }

    /// Every attachment root on `wearer`'s avatar, HUDs and temporary
    /// attachments included, in no particular order: the objects the
    /// reference's `LLVOAvatar::mAttachmentPoints` hold between them.
    pub fn attachments_worn_by<'state>(
        &'state self,
        avatars: &'state AvatarState,
        wearer: AgentKey,
    ) -> impl Iterator<Item = (ScopedObjectId, &'state TrackedObject)> + 'state {
        self.objects.iter().filter_map(move |(scoped, tracked)| {
            (tracked.attachment_point.is_some() && avatars.agent_of(tracked.parent) == Some(wearer))
                .then_some((*scoped, tracked))
        })
    }

    /// The raw attachment-point id tracked object `scoped` is worn on — its own,
    /// or its attachment root's for a linked child prim — or `None` when it is
    /// not part of an attachment. HUD points included, unlike
    /// [`wearer_of`](Self::wearer_of): the caller decides what a point means.
    ///
    /// A worn rigged mesh draws from submeshes parented to its wearer's body
    /// rather than to the point's node, so what the point says about it (the
    /// first-person view hides a mesh head worn on the Skull) has to be looked
    /// up through the object, not the hierarchy.
    #[must_use]
    pub fn attachment_point_of(&self, scoped: ScopedObjectId) -> Option<u8> {
        let mut current = scoped;
        for _ in 0..MAX_PARENT_WALK {
            let tracked = self.objects.get(&current)?;
            if let Some(point) = tracked.attachment_point {
                return Some(point);
            }
            if tracked.is_root {
                return None;
            }
            current = tracked.parent;
        }
        None
    }

    /// The wire-side facts the avatar render-cost model needs about one tracked
    /// prim (`crate::avatar_complexity`), or `None` if it is not tracked.
    ///
    /// Like [`static_collider_facts`](Self::static_collider_facts) this reads
    /// state the resource already holds rather than adding a per-entity mirror —
    /// the cost is evaluated for a handful of avatars at a time, never per frame
    /// for the whole scene.
    #[must_use]
    pub fn complexity_facts(&self, scoped: &ScopedObjectId) -> Option<PrimComplexityFacts<'_>> {
        let tracked = self.objects.get(scoped)?;
        let sculpt = tracked.extra.sculpt.map(|sculpt| sculpt.texture);
        Some(PrimComplexityFacts {
            entity: tracked.entity,
            scale: tracked.scale,
            shape: tracked.shape.shape,
            mesh: match sculpt {
                Some(SculptOrMeshKey::Mesh(key)) => Some(key),
                _other => None,
            },
            sculpt_map: match sculpt {
                Some(SculptOrMeshKey::Sculpt(key)) => Some(key),
                _other => None,
            },
            texture_entry: &tracked.texture_entry,
            flexi: tracked.extra.flexible.is_some(),
            light: tracked.extra.light.is_some(),
            animated: tracked.animated,
            is_root: tracked.is_root,
            texture_animated: tracked.texture_animation.is_some(),
        })
    }
}

/// The object `tracked` hangs off in the children index: its parent when it is
/// a linkset child or a worn attachment, and `None` when it is a root — a root
/// names *itself* as parent (the wire marks one with a zero parent id), so
/// filing it under that would make it its own child.
///
/// This is the single definition of what the index mirrors; every place that
/// files or unfiles an object goes through it, so the index and the `parent`
/// links cannot drift apart on a case one of them forgot.
const fn child_of(tracked: &TrackedObject) -> Option<ScopedObjectId> {
    if tracked.is_root {
        None
    } else {
        Some(tracked.parent)
    }
}

/// File `scoped` under `parent` in `children`, ignoring a repeat (an object is
/// listed once, however often its update is re-applied).
fn index_child(
    children: &mut HashMap<ScopedObjectId, Vec<ScopedObjectId>>,
    parent: ScopedObjectId,
    scoped: ScopedObjectId,
) {
    let siblings = children.entry(parent).or_default();
    if !siblings.contains(&scoped) {
        siblings.push(scoped);
    }
}

/// Unfile `scoped` from `parent` in `children`, forgetting the list once it
/// empties — otherwise a region's worth of dead roots accumulates as empty
/// vectors keyed by objects nothing tracks any more.
fn unindex_child(
    children: &mut HashMap<ScopedObjectId, Vec<ScopedObjectId>>,
    parent: ScopedObjectId,
    scoped: ScopedObjectId,
) {
    let Some(siblings) = children.get_mut(&parent) else {
        return;
    };
    siblings.retain(|id| *id != scoped);
    if siblings.is_empty() {
        let _emptied = children.remove(&parent);
    }
}

/// Move `scoped` from `before`'s child list to `now`'s — a relink, an unlink
/// (`now` is `None`), or a child whose root arrived after it. Either end may be
/// absent, since a root is nobody's child.
fn reindex_child(
    children: &mut HashMap<ScopedObjectId, Vec<ScopedObjectId>>,
    scoped: ScopedObjectId,
    before: Option<ScopedObjectId>,
    now: Option<ScopedObjectId>,
) {
    if let Some(parent) = before {
        unindex_child(children, parent, scoped);
    }
    if let Some(parent) = now {
        index_child(children, parent, scoped);
    }
}

/// A mutable borrow of one tracked object that keeps [`ObjectState`]'s children
/// index in step with it.
///
/// Every `&mut TrackedObject` outside this module comes from
/// [`ObjectState::tracked_mut`], and therefore through here: the borrow notes
/// where the object hung when it was taken, and on drop re-files it if the
/// holder moved it — relinked it to another root, unlinked it into a root of
/// its own, or worn it on an avatar. Nothing has to remember to call anything.
#[derive(Debug)]
pub struct TrackedObjectMut<'state> {
    /// The borrowed object.
    tracked: &'state mut TrackedObject,
    /// The index to re-file it in, borrowed from the same [`ObjectState`].
    children: &'state mut HashMap<ScopedObjectId, Vec<ScopedObjectId>>,
    /// The borrowed object's own scoped id — what the index lists.
    scoped: ScopedObjectId,
    /// What it hung off when the borrow was taken.
    before: Option<ScopedObjectId>,
}

impl core::ops::Deref for TrackedObjectMut<'_> {
    type Target = TrackedObject;

    fn deref(&self) -> &TrackedObject {
        self.tracked
    }
}

impl core::ops::DerefMut for TrackedObjectMut<'_> {
    fn deref_mut(&mut self) -> &mut TrackedObject {
        self.tracked
    }
}

impl Drop for TrackedObjectMut<'_> {
    fn drop(&mut self) {
        let now = child_of(self.tracked);
        if now != self.before {
            reindex_child(self.children, self.scoped, self.before, now);
        }
    }
}

impl crate::world_scoped::WorldScoped for ObjectState {
    fn purge_world(&mut self, _purge: crate::world_scoped::WorldPurge, commands: &mut Commands) {
        self.purge(commands);
    }
}

/// The wire-side facts [`ObjectState::complexity_facts`] surfaces for the avatar
/// render-cost model: everything the reference's `LLVOVolume::getRenderCost`
/// reads off one prim, without exposing the tracked object itself.
#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per input the reference's render-cost formula reads off a prim"
)]
pub struct PrimComplexityFacts<'state> {
    /// The prim's scene entity — the handle the jelly render uses to hide it (and
    /// the key its particle-system component is queried by).
    pub entity: Entity,
    /// The prim's size along each axis, in Second Life metres.
    pub scale: Vec3,
    /// The prim's path / profile shape parameters, from which a non-mesh prim's
    /// per-level triangle counts are estimated.
    pub shape: PrimShapeParams,
    /// The mesh asset key when the prim is a mesh, else `None`.
    pub mesh: Option<MeshKey>,
    /// The sculpt-map texture when the prim is a legacy sculpt, else `None` (it
    /// counts as one of the prim's textures, as in the reference).
    pub sculpt_map: Option<TextureKey>,
    /// The prim's raw `TextureEntry` bytes (per-face texture, tint, glow, bump,
    /// shiny, tex-gen and media flags).
    pub texture_entry: &'state [u8],
    /// Whether the prim is flexible (the reference's heaviest multiplier).
    pub flexi: bool,
    /// Whether the prim emits light.
    pub light: bool,
    /// Whether the prim is an animated object (animesh).
    pub animated: bool,
    /// Whether the prim is a linkset root.
    pub is_root: bool,
    /// Whether the prim carries a texture animation (`llSetTextureAnim`).
    pub texture_animated: bool,
}

/// The wire-side facts [`ObjectState::static_collider_facts`] surfaces for the
/// static collider index: enough to pick a prim's collision layer and shape source
/// without a dedicated per-entity component.
#[derive(Debug, Clone, Copy)]
pub struct StaticColliderFacts {
    /// The object's full (grid-wide) key — how its physics-shape data is keyed in
    /// `ObjectPhysicsShapes`(crate::physics::ObjectPhysicsShapes).
    pub full_key: ObjectKey,
    /// Whether the prim is phantom (`FLAGS_PHANTOM`): indexed but not collidable.
    pub phantom: bool,
    /// The mesh asset key when the prim is a mesh, else `None` (a plain prim or
    /// sculpt whose collider comes from its tessellated geometry).
    pub mesh: Option<MeshKey>,
    /// Whether the prim is a flexi prim (skip — its geometry is not holder-scaled).
    pub flexi: bool,
}

/// What [`ObjectState::edit_data`] reports for one tracked object — the
/// last-received wire-side state the build floater's parameter tabs edit.
#[derive(Debug, Clone, Copy)]
pub struct ObjectEditData<'state> {
    /// The object class byte (`PCode`); only a [`pcode::PRIMITIVE`] is
    /// shape-editable.
    pub pcode: u8,
    /// The quantized path/profile shape parameters.
    pub shape: PrimShapeParams,
    /// The physical-material byte (`LL_MCODE_*`).
    pub material: u8,
    /// The object's `PrimFlags` bits (physical / temporary / phantom live
    /// here).
    pub update_flags: u32,
    /// The object's click action byte (`ClickAction`), for the General tab's
    /// "Click to:" combo.
    pub click_action: u8,
    /// The object's complete extra parameters (flexi, light, sculpt, …).
    pub extra: &'state ObjectExtraParams,
    /// The object's size in Second Life metres, as the simulator last sent it.
    pub scale: Vec3,
}

/// What [`ObjectState::pick_summary`] resolves a picked prim to: the identities
/// the object context menu's actions need, and the flag bits its enable gates
/// read. See `crate::object_menu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectPickSummary {
    /// The picked prim itself — the touch and sit target.
    pub picked_scoped: ScopedObjectId,
    /// The picked prim's full (grid-wide) key — what `AgentRequestSit` targets.
    pub picked_full: ObjectKey,
    /// The linkset root — what take / delete / return derez.
    pub root_scoped: ScopedObjectId,
    /// The root's full key — what a properties(-family) request queries.
    pub root_full: ObjectKey,
    /// The union of the picked prim's and the root's `PrimFlags` bits.
    pub flags: u32,
    /// The root's own `PrimFlags` bits — what a question about the whole
    /// object reads, such as whether its contents may be opened (the
    /// reference's `parent->allowOpen()`).
    pub root_flags: u32,
    /// The picked prim's own click action ([`TrackedObject::click_action`]).
    pub picked_click_action: u8,
    /// The root's click action — the attachment root's for a worn chain.
    pub root_click_action: u8,
    /// Whether the picked chain is worn on an avatar (including HUDs) — such a
    /// pick belongs to the attachment pies (`crate::attachment_menu`), not the
    /// object one.
    pub attachment: bool,
    /// For a worn chain, the scoped id of the **avatar object** the attachment
    /// root hangs on (its wearer), resolvable to an agent via
    /// [`crate::AvatarState::agent_of`]; `None`
    /// for an ordinary in-world object.
    pub wearer: Option<ScopedObjectId>,
}

/// Despawn every face child entity of a prim (used before rebuilding on a shape
/// change), leaving the caller to clear the tracked list.
pub fn despawn_prim_faces(face_entities: &[Entity], commands: &mut Commands) {
    for &face in face_entities {
        commands.entity(face).try_despawn();
    }
}

/// A minimal decoded [`sl_client_bevy::Object`] with the given `pcode`, at a
/// root position, no sculpt — the shared seed every test fixture mutates into
/// shape (the object-graph queries' tests here, the object layer's and the
/// viewer's fixture world all build on it, so "a bare object" means the same
/// thing in every tier).
#[doc(hidden)]
#[must_use]
pub fn fixture_object(pcode: u8) -> sl_client_bevy::Object {
    /// The zero vector (`Vector` does not derive `Default`).
    const ZERO: sl_client_bevy::Vector = sl_client_bevy::Vector {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    sl_client_bevy::Object {
        region_handle: sl_client_bevy::RegionHandle(0),
        local_id: sl_client_bevy::RegionLocalObjectId(1),
        circuit: sl_client_bevy::CircuitId::new(1),
        full_id: sl_client_bevy::Uuid::from_u128(1).into(),
        parent_id: sl_client_bevy::RegionLocalObjectId(0),
        pcode,
        state: 0,
        crc: 0,
        material: 0,
        click_action: 0,
        update_flags: 0,
        scale: sl_client_bevy::Vector {
            x: 2.0,
            y: 3.0,
            z: 4.0,
        },
        motion: sl_client_bevy::ObjectMotion {
            position: sl_client_bevy::Vector {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
            velocity: ZERO,
            acceleration: ZERO,
            rotation: sl_client_bevy::Rotation {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                s: 1.0,
            },
            angular_velocity: ZERO,
            collision_plane: None,
        },
        owner_id: sl_client_bevy::Uuid::from_u128(0),
        sound: sl_client_bevy::Uuid::from_u128(0),
        gain: 0.0,
        sound_flags: 0,
        sound_radius: 0.0,
        text: String::new(),
        text_color: [0; 4],
        name_value: String::new(),
        media_url: None,
        texture_entry: Vec::new(),
        texture_anim: Vec::new(),
        texture_animation: None,
        shape: sl_client_bevy::PrimShapeParams::default(),
        particle_system: Vec::new(),
        particles: None,
        data: Vec::new(),
        extra_params: Vec::new(),
        extra: sl_client_bevy::ObjectExtraParams::default(),
        properties: None,
        joint_type: 0,
        joint_pivot: ZERO,
        joint_axis_or_anchor: ZERO,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        INITIAL_TREE_TIER, ObjectPickSummary, ObjectState, ShapeFingerprint, TrackedObject,
        fixture_object,
    };
    use bevy::ecs::world::CommandQueue;
    use bevy::prelude::{ChildOf, Commands, Entity, Vec3, World};
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        AgentKey, CircuitId, FlexibleData, LightData, ObjectExtraParams, ObjectKey, PrimLod,
        PrimShapeParams, RegionLocalObjectId, ScopedObjectId, TextureAnimation, Uuid, Vector,
        pcode,
    };

    /// The circuit every fixture object is streamed on. The queries under test
    /// are all within one region, so a single circuit is enough to scope them.
    const CIRCUIT: CircuitId = CircuitId::new(1);

    /// A HUD attachment point (the reference's `31..=38` screen-space range),
    /// which the wearer-side queries deliberately leave out.
    const HUD_POINT: u8 = 31;

    /// The scoped id of the fixture object with region-local id `local`.
    fn scoped(local: u32) -> ScopedObjectId {
        ScopedObjectId::new(CIRCUIT, RegionLocalObjectId::new(local))
    }

    /// A synthetic object table: one spawned entity per tracked object, so the
    /// entity-returning queries have distinct handles to report.
    pub(crate) struct Fixture {
        /// The world the fixture entities are spawned in.
        world: World,
        /// The object table under test.
        pub(crate) state: ObjectState,
    }

    impl Fixture {
        /// An empty table.
        pub(crate) fn new() -> Self {
            Self {
                world: World::new(),
                state: ObjectState::default(),
            }
        }

        /// Track the object with region-local id `local` hanging off `parent`
        /// (its own id when it is a linkset root), worn on `attachment_point`
        /// when it is an attachment. Returns its scoped id.
        pub(crate) fn track(
            &mut self,
            local: u32,
            parent: u32,
            attachment_point: Option<u8>,
        ) -> ScopedObjectId {
            self.track_on(CIRCUIT, local, parent, attachment_point)
        }

        /// [`track`](Self::track) on the circuit `circuit`, which `parent`
        /// is on too.
        fn track_on(
            &mut self,
            circuit: CircuitId,
            local: u32,
            parent: u32,
            attachment_point: Option<u8>,
        ) -> ScopedObjectId {
            let scoped = |local: u32| ScopedObjectId::new(circuit, RegionLocalObjectId::new(local));
            let entity = self.world.spawn_empty().id();
            let id = scoped(local);
            let tracked = TrackedObject {
                entity,
                full_key: ObjectKey::from(Uuid::from_u128(u128::from(local))),
                geometry: entity,
                shape: ShapeFingerprint {
                    pcode: pcode::PRIMITIVE,
                    shape: PrimShapeParams::default(),
                    sculpt: None,
                    grass_spread: None,
                    flexi_softness: None,
                },
                // The wire marks a root by a zero parent id, which the ingest
                // turns into the object naming itself; every fixture follows it.
                parent: scoped(parent),
                is_root: parent == local,
                parented: false,
                attachment_point,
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
            };
            let _replaced = self.state.insert_tracked(id, tracked);
            id
        }

        /// Move a tracked object in the hierarchy the way an update that
        /// relinked it would: through the guarded mutable borrow, so the
        /// children index follows the write.
        fn relink(&mut self, scoped: ScopedObjectId, parent: ScopedObjectId, is_root: bool) {
            if let Some(mut tracked) = self.state.tracked_mut(&scoped) {
                tracked.parent = parent;
                tracked.is_root = is_root;
            }
        }

        /// Give a tracked object its own `PrimFlags` bits, as an update that
        /// carried them would.
        fn flag(&mut self, scoped: ScopedObjectId, update_flags: u32) {
            if let Some(mut tracked) = self.state.tracked_mut(&scoped) {
                tracked.update_flags = update_flags;
            }
        }

        /// Give a tracked object one drawn face, a fresh entity.
        fn give_face(&mut self, scoped: ScopedObjectId) {
            let face = self.world.spawn_empty().id();
            if let Some(mut tracked) = self.state.tracked_mut(&scoped) {
                tracked.face_entities.push(face);
            }
        }

        /// Make a tracked object an avatar (`pcode` 47).
        fn make_avatar(&mut self, scoped: ScopedObjectId) {
            if let Some(mut tracked) = self.state.tracked_mut(&scoped) {
                tracked.shape.pcode = pcode::AVATAR;
            }
        }

        /// The entity the fixture spawned for a tracked object.
        fn entity(&self, scoped: ScopedObjectId) -> Option<Entity> {
            self.state.entity_by_scoped(&scoped)
        }

        /// Run `act` with a [`Commands`] over the fixture world, applying its
        /// queue afterwards — how the despawning queries are exercised without
        /// a schedule.
        fn with_commands<R>(
            &mut self,
            act: impl FnOnce(&mut ObjectState, &mut Commands) -> R,
        ) -> R {
            let mut queue = CommandQueue::default();
            let outcome = {
                let mut commands = Commands::new(&mut queue, &self.world);
                act(&mut self.state, &mut commands)
            };
            queue.apply(&mut self.world);
            outcome
        }
    }

    /// An inventory item finds the attachment root it put on its wearer — and
    /// only that: not the same item id echoed on someone else's attachment, not
    /// a rezzed (unworn) object naming it, and nothing for an item not worn.
    #[test]
    fn a_worn_item_finds_its_own_attachment_root_and_nothing_else() {
        let me = AgentKey::from(Uuid::from_u128(0xA1));
        let them = AgentKey::from(Uuid::from_u128(0xA2));
        let item = Uuid::from_u128(0x17E);
        let mut fixture = Fixture::new();
        let my_avatar = fixture.track(1, 1, None);
        let their_avatar = fixture.track(2, 2, None);
        let theirs = fixture.track(11, 2, Some(6));
        let rezzed = fixture.track(12, 12, None);
        let mine = fixture.track(13, 1, Some(2));
        let _mine_child = fixture.track(14, 13, None);
        // The wire leaves `owner_id` nil on an attachment (it is the attached
        // sound's owner); the fixture does too, so only the parent can match.
        for scoped in [theirs, rezzed, mine] {
            if let Some(mut tracked) = fixture.state.tracked_mut(&scoped) {
                tracked.attachment_item = Some(item);
            }
        }
        let mut avatars = super::AvatarState::default();
        avatars.by_scoped.insert(my_avatar, me);
        avatars.by_scoped.insert(their_avatar, them);

        assert_eq!(
            fixture
                .state
                .worn_attachment_of_item(&avatars, me, item)
                .map(|(scoped, _tracked)| scoped),
            Some(mine)
        );
        assert_eq!(
            fixture
                .state
                .worn_attachment_of_item(&avatars, them, item)
                .map(|(scoped, _tracked)| scoped),
            Some(theirs),
            "the wearer is the avatar object the root hangs off"
        );
        assert!(
            fixture
                .state
                .worn_attachment_of_item(&avatars, me, Uuid::from_u128(0xBAD))
                .is_none()
        );
        if let Some(mut tracked) = fixture.state.tracked_mut(&mine) {
            tracked.attachment_item = None;
        }
        assert!(
            fixture
                .state
                .worn_attachment_of_item(&avatars, me, item)
                .is_none(),
            "neither their attachment nor a rezzed copy is ours to reach"
        );
    }

    /// The worn set is the inventory attachments on the wearer's own avatar:
    /// not another avatar's, not a rezzed copy, and not a temporary attachment
    /// (whose `AttachItemID` is its own id, naming no inventory item).
    #[test]
    fn the_worn_set_is_the_inventory_attachments_on_the_wearers_avatar() {
        let me = AgentKey::from(Uuid::from_u128(0xA1));
        let them = AgentKey::from(Uuid::from_u128(0xA2));
        let mut fixture = Fixture::new();
        let my_avatar = fixture.track(1, 1, None);
        let their_avatar = fixture.track(2, 2, None);
        let mine = fixture.track(13, 1, Some(2));
        let theirs = fixture.track(11, 2, Some(6));
        let rezzed = fixture.track(12, 12, None);
        let temp = fixture.track(15, 1, Some(35));
        for (scoped, item) in [
            (mine, Uuid::from_u128(0x17E)),
            (theirs, Uuid::from_u128(0x17F)),
            (rezzed, Uuid::from_u128(0x180)),
            // The fixture's full key is the local id, so this is "its own id".
            (temp, Uuid::from_u128(15)),
        ] {
            if let Some(mut tracked) = fixture.state.tracked_mut(&scoped) {
                tracked.attachment_item = Some(item);
            }
        }
        let mut avatars = super::AvatarState::default();
        avatars.by_scoped.insert(my_avatar, me);
        avatars.by_scoped.insert(their_avatar, them);

        let worn: Vec<(Uuid, ScopedObjectId)> = fixture
            .state
            .inventory_attachments_worn_by(&avatars, me)
            .collect();
        assert_eq!(worn, vec![(Uuid::from_u128(0x17E), my_avatar)]);

        // Every attachment root on the avatar counts the temporary one too.
        let mut roots: Vec<ScopedObjectId> = fixture
            .state
            .attachments_worn_by(&avatars, me)
            .map(|(scoped, _tracked)| scoped)
            .collect();
        roots.sort_unstable_by_key(|scoped| scoped.id().0);
        assert_eq!(roots, vec![mine, temp]);
        assert_eq!(fixture.state.attachment_count_of(&avatars, me), 2);
    }

    /// The root comes first and its children follow in region-local id order —
    /// the stable ordering the prim-navigation buttons and the link-number
    /// read-out rely on, since the wire carries no true link order.
    #[test]
    fn a_linkset_lists_its_root_first_then_its_children_by_local_id() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let later = fixture.track(30, 10, None);
        let earlier = fixture.track(20, 10, None);

        assert_eq!(
            fixture.state.linkset_members(&root),
            vec![root, earlier, later]
        );
        assert_eq!(fixture.state.linkset_prim_count(&root), 3);
    }

    /// A linkset holds only its own child prims: another linkset's children and
    /// anything worn on this object are not part of it.
    #[test]
    fn a_linkset_excludes_another_linksets_children_and_its_own_attachments() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let child = fixture.track(11, 10, None);
        let _worn = fixture.track(12, 10, Some(6));
        let _elsewhere_root = fixture.track(20, 20, None);
        let _elsewhere_child = fixture.track(21, 20, None);

        assert_eq!(fixture.state.linkset_members(&root), vec![root, child]);
    }

    /// An untracked root yields nothing at all, and a childless one yields only
    /// itself — the two edges the link-limit guard counts against.
    #[test]
    fn an_untracked_linkset_is_empty_and_a_lone_prim_is_one() {
        let mut fixture = Fixture::new();
        let lone = fixture.track(10, 10, None);

        assert_eq!(fixture.state.linkset_members(&scoped(99)), Vec::new());
        assert_eq!(fixture.state.linkset_prim_count(&scoped(99)), 0);
        assert_eq!(fixture.state.linkset_members(&lone), vec![lone]);
    }

    /// A picked linked part resolves to its root, a root to itself, and a worn
    /// prim to nothing — an attachment hangs off an avatar, not a linkset.
    #[test]
    fn the_linkset_root_of_a_part_is_its_parent_and_an_attachment_has_none() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let child = fixture.track(11, 10, None);
        let worn = fixture.track(12, 10, Some(6));

        assert_eq!(fixture.state.linkset_root_of(&root), Some(root));
        assert_eq!(fixture.state.linkset_root_of(&child), Some(root));
        assert_eq!(fixture.state.linkset_root_of(&worn), None);
        assert_eq!(fixture.state.linkset_root_of(&scoped(99)), None);
    }

    /// Killing a linkset root takes its children with it, and reports every
    /// id it dropped — the handle the derender path keeps on objects the
    /// simulator will not stream again.
    #[test]
    fn removing_a_root_drops_its_children_and_names_them_all() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let first = fixture.track(11, 10, None);
        let second = fixture.track(12, 10, None);
        let bystander = fixture.track(20, 20, None);

        let mut dropped =
            fixture.with_commands(|state, commands| state.remove_object(root, commands));
        let head = dropped.first().copied();
        dropped.sort_by_key(|id| id.id);

        assert_eq!(head, Some(root), "the removed root is reported first");
        assert_eq!(dropped, vec![root, first, second]);
        assert!(fixture.state.objects().contains_key(&bystander));
        assert_eq!(fixture.state.objects().len(), 1);
    }

    /// An avatar object's removal takes the whole worn chain — the attachment
    /// root hanging off it and that root's own linked prims.
    #[test]
    fn removing_an_avatar_drops_the_attachments_worn_on_it() {
        let mut fixture = Fixture::new();
        let avatar = fixture.track(1, 1, None);
        let worn_root = fixture.track(10, 1, Some(6));
        let worn_child = fixture.track(11, 10, None);

        let mut dropped =
            fixture.with_commands(|state, commands| state.remove_object(avatar, commands));
        dropped.sort_by_key(|id| id.id);

        assert_eq!(dropped, vec![avatar, worn_root, worn_child]);
        assert!(fixture.state.objects().is_empty());
    }

    /// A vehicle handed over to a neighbour region keeps its rider and what
    /// the rider wears: the region entered's copy is tracked before the copy
    /// left behind is removed, and that removal hands the rider over to the
    /// new copy — re-filed and re-parented to its entity — instead of taking
    /// it, and its attachment, down with the old one.
    #[test]
    fn removing_a_handed_over_copy_hands_its_children_to_the_other()
    -> Result<(), Box<dyn core::error::Error>> {
        let mut fixture = Fixture::new();
        let left = fixture.track(10, 10, None);
        let rider = fixture.track(11, 10, None);
        let worn = fixture.track(12, 11, Some(6));
        let entered = fixture.track_on(CircuitId::new(2), 110, 110, None);
        let joint = fixture.world.spawn_empty().id();
        let entity_of = |scoped| {
            fixture
                .entity(scoped)
                .ok_or("a fixture object has an entity")
        };
        let left_entity = entity_of(left)?;
        let rider_entity = entity_of(rider)?;
        let worn_entity = entity_of(worn)?;
        let entered_entity = entity_of(entered)?;
        fixture
            .world
            .entity_mut(rider_entity)
            .insert(ChildOf(left_entity));
        fixture.world.entity_mut(worn_entity).insert(ChildOf(joint));
        for (scoped, key_of) in [(rider, rider), (worn, worn), (entered, left)] {
            if let Some(mut tracked) = fixture.state.tracked_mut(&scoped) {
                tracked.parented = true;
                tracked.full_key = ObjectKey::from(Uuid::from_u128(u128::from(key_of.id.0)));
            }
        }

        let dropped = fixture.with_commands(|state, commands| state.remove_object(left, commands));

        assert_eq!(dropped, vec![left], "only the old copy is dropped");
        assert!(fixture.world.get_entity(left_entity).is_err());
        assert_eq!(fixture.state.children_of(&entered), &[rider]);
        assert_eq!(
            fixture
                .state
                .objects()
                .get(&rider)
                .map(|tracked| tracked.parent),
            Some(entered)
        );
        assert_eq!(
            fixture
                .world
                .get::<ChildOf>(rider_entity)
                .map(ChildOf::parent),
            Some(entered_entity),
            "the rider hangs off the new copy's entity"
        );
        assert_eq!(fixture.state.children_of(&rider), &[worn]);
        assert_eq!(
            fixture
                .world
                .get::<ChildOf>(worn_entity)
                .map(ChildOf::parent),
            Some(joint),
            "an attachment stays on its wearer's joint"
        );
        Ok(())
    }

    /// A `KillObject` for something this viewer never tracked drops nothing and
    /// reports nothing.
    #[test]
    fn removing_an_untracked_object_drops_nothing() {
        let mut fixture = Fixture::new();
        let kept = fixture.track(10, 10, None);

        let dropped =
            fixture.with_commands(|state, commands| state.remove_object(scoped(99), commands));

        assert_eq!(dropped, Vec::new());
        assert!(fixture.state.objects().contains_key(&kept));
    }

    /// The worn index groups attachment roots under the avatar wearing them,
    /// and leaves HUDs out: they hang off your own screen, are drawn for nobody
    /// else, and the reference likewise keeps them out of a wearer's
    /// complexity.
    #[test]
    fn worn_roots_are_grouped_by_wearer_and_huds_are_left_out() {
        let mut fixture = Fixture::new();
        let wearer = fixture.track(1, 1, None);
        let other = fixture.track(2, 2, None);
        let worn = fixture.track(10, 1, Some(6));
        let _worn_child = fixture.track(11, 10, None);
        let _hud = fixture.track(12, 1, Some(HUD_POINT));
        let worn_elsewhere = fixture.track(20, 2, Some(6));

        let by_wearer = fixture.state.attachment_roots_by_wearer();

        assert_eq!(by_wearer.get(&wearer), Some(&vec![worn]));
        assert_eq!(by_wearer.get(&other), Some(&vec![worn_elsewhere]));
        assert_eq!(by_wearer.len(), 2);
    }

    /// A linked prim of a worn linkset is chased up to its attachment root to
    /// find the avatar it is worn on; a HUD's chain reports no wearer, and an
    /// in-world prim none either.
    #[test]
    fn a_linked_child_of_an_attachment_finds_its_wearer() {
        let mut fixture = Fixture::new();
        let wearer = fixture.track(1, 1, None);
        let worn_root = fixture.track(10, 1, Some(6));
        let worn_child = fixture.track(11, 10, None);
        let hud_child = {
            let _hud_root = fixture.track(12, 1, Some(HUD_POINT));
            fixture.track(13, 12, None)
        };
        let loose = fixture.track(20, 20, None);

        assert_eq!(fixture.state.wearer_of(worn_root), Some(wearer));
        assert_eq!(fixture.state.wearer_of(worn_child), Some(wearer));
        assert_eq!(fixture.state.wearer_of(hud_child), None);
        assert_eq!(fixture.state.wearer_of(loose), None);

        // The raw point, unlike the wearer, is reported for a HUD too.
        assert_eq!(fixture.state.attachment_point_of(worn_child), Some(6));
        assert_eq!(
            fixture.state.attachment_point_of(hud_child),
            Some(HUD_POINT)
        );
        assert_eq!(fixture.state.attachment_point_of(loose), None);
    }

    /// A fresh-circuit teleport purges the whole table; nothing survives it.
    #[test]
    fn a_purge_forgets_every_tracked_object() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let _child = fixture.track(11, 10, None);

        fixture.with_commands(|state, commands| state.purge(commands));

        assert!(fixture.state.objects().is_empty());
        assert_eq!(fixture.state.linkset_members(&root), Vec::new());
        assert!(fixture.state.children_of(&root).is_empty());
        assert!(fixture.state.origin().is_none());
    }

    /// Relinking a child to another root moves it between the two linksets. The
    /// index has to follow the `parent` write that did it, which is the whole
    /// reason a mutable borrow of a tracked object is a guard and not a plain
    /// `&mut`.
    #[test]
    fn a_relinked_child_leaves_one_linkset_and_joins_the_other() {
        let mut fixture = Fixture::new();
        let first = fixture.track(10, 10, None);
        let second = fixture.track(20, 20, None);
        let child = fixture.track(11, 10, None);

        fixture.relink(child, second, false);

        assert_eq!(fixture.state.linkset_members(&first), vec![first]);
        assert_eq!(fixture.state.linkset_members(&second), vec![second, child]);
    }

    /// Unlinking a child makes it a root: it belongs to no linkset but its own,
    /// and the set it left no longer reports it.
    #[test]
    fn an_unlinked_child_becomes_a_linkset_of_its_own() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let child = fixture.track(11, 10, None);

        // What the ingest writes for an update whose parent id is zero.
        fixture.relink(child, child, true);

        assert_eq!(fixture.state.linkset_members(&root), vec![root]);
        assert_eq!(fixture.state.linkset_members(&child), vec![child]);
        assert!(fixture.state.children_of(&root).is_empty());
    }

    /// A child prim routinely arrives before the root it names. It is filed
    /// against that absent root all the same, which is how the object ingest
    /// finds the waiting children the moment the root turns up.
    #[test]
    fn a_child_whose_root_has_not_arrived_is_listed_against_it() {
        let mut fixture = Fixture::new();
        let orphan = fixture.track(11, 10, None);
        let root = scoped(10);

        assert_eq!(fixture.state.children_of(&root), [orphan]);
        assert_eq!(
            fixture.state.linkset_members(&root),
            Vec::new(),
            "an untracked root is still not a linkset"
        );
    }

    /// Dropping objects one at a time leaves nothing behind in the index —
    /// neither a dead child in a live root's list, nor an empty list keyed by a
    /// root nothing tracks any more.
    #[test]
    fn removing_objects_leaves_no_ghosts_in_the_index() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let first = fixture.track(11, 10, None);
        let second = fixture.track(12, 10, None);

        fixture.with_commands(|state, commands| state.remove_object(first, commands));
        assert_eq!(fixture.state.children_of(&root), [second]);

        fixture.with_commands(|state, commands| state.remove_object(root, commands));
        assert!(fixture.state.objects().is_empty());
        assert!(fixture.state.children_of(&root).is_empty());
    }

    /// An object that names itself as its parent without claiming to be a root
    /// is malformed, and used to hang the descendant walk forever. It now
    /// terminates, and the object is not listed as its own linkset child.
    #[test]
    fn an_object_parented_to_itself_does_not_hang_the_walk() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        fixture.relink(root, root, false);

        assert_eq!(fixture.state.linkset_members(&root), vec![root]);
        let dropped = fixture.with_commands(|state, commands| state.remove_object(root, commands));
        assert_eq!(dropped, vec![root]);
    }

    /// The minimap's object layer holds every in-world prim, a linkset child
    /// carrying its root's agent-relative bits — and leaves out avatars (they
    /// belong to the avatar layer, once per agent rather than once per region
    /// streaming them) and everything worn, an attachment's own children too.
    #[test]
    fn the_minimap_holds_in_world_prims_with_their_roots_flags() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let child = fixture.track(11, 10, None);
        let lone = fixture.track(20, 20, None);
        let avatar = fixture.track(1, 1, None);
        fixture.make_avatar(avatar);
        let worn = fixture.track(30, 1, Some(2));
        let worn_child = fixture.track(31, 30, None);
        fixture.flag(root, 0b0100);
        fixture.flag(child, 0b0001);
        fixture.flag(lone, 0b1000);
        for skipped in [worn, worn_child] {
            fixture.flag(skipped, 0b0010);
        }

        let mut plotted = fixture.state.minimap_objects();
        plotted.sort_by_key(|(entity, _flags)| *entity);
        let mut expected: Vec<(Entity, u32)> = [(root, 0b0100), (child, 0b0101), (lone, 0b1000)]
            .into_iter()
            .filter_map(|(scoped, flags)| fixture.entity(scoped).map(|entity| (entity, flags)))
            .collect();
        expected.sort_by_key(|(entity, _flags)| *entity);
        assert_eq!(plotted, expected);
    }

    /// A child whose root has not arrived yet is still on the map, with its own
    /// bits only: nothing says it is worn, and leaving it off would lose a
    /// visible object to a stream ordering.
    #[test]
    fn a_child_without_its_root_is_on_the_minimap_with_its_own_flags() {
        let mut fixture = Fixture::new();
        let orphan = fixture.track(11, 10, None);
        fixture.flag(orphan, 0b0001);
        let expected: Vec<(Entity, u32)> = fixture
            .entity(orphan)
            .map(|entity| (entity, 0b0001))
            .into_iter()
            .collect();
        assert_eq!(fixture.state.minimap_objects(), expected);
    }

    /// A pick on a linkset child resolves to the linkset root for the derez
    /// actions, keeps the child as the touch target, and unions the two prims'
    /// flags while also reporting the root's alone.
    #[test]
    fn a_pick_on_a_child_resolves_its_root_and_unions_the_flags() {
        let mut fixture = Fixture::new();
        let root = fixture.track(10, 10, None);
        let child = fixture.track(11, 10, None);
        fixture.flag(root, 0b0100);
        fixture.flag(child, 0b0001);
        if let Some(mut tracked) = fixture.state.tracked_mut(&child) {
            tracked.click_action = 1;
        }

        assert_eq!(
            fixture.state.pick_summary(child),
            Some(ObjectPickSummary {
                picked_scoped: child,
                picked_full: ObjectKey::from(Uuid::from_u128(11)),
                root_scoped: root,
                root_full: ObjectKey::from(Uuid::from_u128(10)),
                flags: 0b0101,
                root_flags: 0b0100,
                picked_click_action: 1,
                root_click_action: 0,
                attachment: false,
                wearer: None,
            })
        );
    }

    /// A pick on a worn object's child stops at the attachment root — the
    /// object carrying the attachment point — and names the avatar it hangs
    /// on, never walking on into the avatar itself.
    #[test]
    fn a_pick_on_a_worn_child_stops_at_the_attachment_root() {
        let mut fixture = Fixture::new();
        let avatar = fixture.track(1, 1, None);
        fixture.make_avatar(avatar);
        let worn = fixture.track(30, 1, Some(2));
        let worn_child = fixture.track(31, 30, None);
        fixture.flag(avatar, 0b1000);

        let summary = fixture.state.pick_summary(worn_child);
        assert_eq!(
            summary.map(|summary| (summary.root_scoped, summary.attachment, summary.wearer)),
            Some((worn, true, Some(avatar)))
        );
        assert_eq!(
            summary.map(|summary| summary.flags),
            Some(0),
            "the wearer's bits are not the attachment's"
        );
        assert_eq!(
            fixture
                .state
                .pick_summary(worn)
                .map(|summary| (summary.root_scoped, summary.wearer)),
            Some((worn, Some(avatar)))
        );
    }

    /// Picking an object the viewer does not track resolves to nothing, and a
    /// child whose root has not arrived is its own root until it does.
    #[test]
    fn an_untracked_pick_is_none_and_an_orphan_is_its_own_root() {
        let mut fixture = Fixture::new();
        let orphan = fixture.track(11, 10, None);
        assert_eq!(fixture.state.pick_summary(scoped(99)), None);
        assert_eq!(
            fixture
                .state
                .pick_summary(orphan)
                .map(|summary| summary.root_scoped),
            Some(orphan)
        );
    }

    /// Two objects naming each other as parent, neither a root, are malformed;
    /// the parent walks are bounded and still answer.
    #[test]
    fn a_parent_cycle_does_not_hang_the_pick_or_the_minimap() {
        let mut fixture = Fixture::new();
        let first = fixture.track(10, 11, None);
        let _second = fixture.track(11, 10, None);
        assert_eq!(
            fixture
                .state
                .pick_summary(first)
                .map(|summary| summary.attachment),
            Some(false)
        );
        assert_eq!(fixture.state.minimap_objects().len(), 2);
    }

    /// The tracked record of a root prim exactly as the last applied update,
    /// `object`, left it.
    fn tracked_from(object: &sl_client_bevy::Object) -> TrackedObject {
        TrackedObject {
            entity: Entity::PLACEHOLDER,
            full_key: object.full_id,
            geometry: Entity::PLACEHOLDER,
            shape: ShapeFingerprint::of(object),
            parent: scoped(1),
            is_root: true,
            parented: true,
            attachment_point: None,
            attachment_item: None,
            owner_id: AgentKey::from(Uuid::nil()),
            update_flags: object.update_flags,
            click_action: object.click_action,
            material: object.material,
            extra: object.extra.clone(),
            texture_animation: object.texture_animation,
            particles: object.particles.clone(),
            text: object.text.clone(),
            text_color: object.text_color,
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

    /// A steady particle stream, as `llParticleSystem` sets one.
    fn steady_stream() -> sl_client_bevy::ParticleSystem {
        /// The zero vector.
        const fn zero() -> Vector {
            Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }
        }
        sl_client_bevy::ParticleSystem {
            crc: 1,
            flags: 0,
            pattern: sl_client_bevy::particle_pattern::EXPLODE,
            max_age: 0.0,
            start_age: 0.0,
            inner_angle: 0.0,
            outer_angle: 0.0,
            burst_rate: 0.1,
            burst_radius: 0.0,
            burst_speed_min: 0.3,
            burst_speed_max: 0.5,
            burst_part_count: 2,
            angular_velocity: zero(),
            acceleration: zero(),
            texture_id: None,
            target_id: None,
            part_flags: 0,
            part_max_age: 3.0,
            part_start_color: [255; 4],
            part_end_color: [255; 4],
            part_start_scale: [0.1, 0.1],
            part_end_scale: [0.1, 0.1],
            part_start_glow: 0.0,
            part_end_glow: 0.0,
            part_blend_func_source: 7,
            part_blend_func_dest: 9,
        }
    }

    /// An update that stops an emitter (`llParticleSystem([])`, an empty
    /// block) or re-tunes it changes nothing else the gate compares, and is a
    /// change all the same: the particle component must hear of it. Found on
    /// the live OpenSim, where a script that only stopped its stream left the
    /// cloud drawing.
    #[test]
    fn starting_retuning_or_stopping_an_emitter_is_a_change() {
        let mut emitting = fixture_object(pcode::PRIMITIVE);
        emitting.particles = Some(steady_stream());
        let tracked = tracked_from(&emitting);
        assert!(!tracked.non_motion_blocks_changed(&emitting, true, scoped(1), None));

        let mut stopped = emitting.clone();
        stopped.particles = None;
        assert!(
            tracked.non_motion_blocks_changed(&stopped, true, scoped(1), None),
            "a stopped emitter"
        );

        let mut retuned = emitting.clone();
        if let Some(system) = retuned.particles.as_mut() {
            system.burst_rate = 0.5;
        }
        assert!(
            tracked.non_motion_blocks_changed(&retuned, true, scoped(1), None),
            "a re-tuned emitter"
        );

        let still = tracked_from(&stopped);
        assert!(
            still.non_motion_blocks_changed(&emitting, true, scoped(1), None),
            "a started emitter"
        );
    }

    /// An update that only moves the object changes no non-motion block, so
    /// the component refresh is skipped; the same update with the identity it
    /// was applied under is not a change either.
    #[test]
    fn a_motion_only_update_changes_no_non_motion_block() {
        let applied = fixture_object(pcode::PRIMITIVE);
        let tracked = tracked_from(&applied);
        let mut moved = applied.clone();
        moved.motion.position = Vector {
            x: 99.0,
            y: 1.0,
            z: 2.0,
        };
        moved.motion.velocity = Vector {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        };
        moved.scale = Vector {
            x: 9.0,
            y: 9.0,
            z: 9.0,
        };
        assert!(!tracked.non_motion_blocks_changed(&applied, true, scoped(1), None));
        assert!(!tracked.non_motion_blocks_changed(&moved, true, scoped(1), None));
    }

    /// A named edit to an object update.
    type Edit = (&'static str, fn(&mut sl_client_bevy::Object));

    /// Every input the component helpers read is a change on its own: the
    /// flags, the material, the floating text and its colour, the texture
    /// animation, the particle system, the extra parameters, and the object's
    /// place in a linkset or on an avatar.
    #[test]
    fn each_non_motion_input_is_a_change_on_its_own() {
        let applied = fixture_object(pcode::PRIMITIVE);
        let tracked = tracked_from(&applied);
        let edits: [Edit; 7] = [
            ("particle system", |object| {
                object.particles = Some(steady_stream());
            }),
            ("flags", |object| object.update_flags = 0x10),
            ("material", |object| object.material = 3),
            ("text", |object| object.text = "for sale".to_owned()),
            ("text colour", |object| object.text_color = [255, 0, 0, 255]),
            ("texture animation", |object| {
                object.texture_animation = Some(TextureAnimation {
                    mode: 1,
                    face: -1,
                    size_x: 2,
                    size_y: 2,
                    start: 0.0,
                    length: 4.0,
                    rate: 1.0,
                });
            }),
            ("extra parameters", |object| {
                object.extra.light = Some(LightData {
                    color: [255; 4],
                    radius: 5.0,
                    cutoff: 0.0,
                    falloff: 1.0,
                });
            }),
        ];
        for (what, edit) in edits {
            let mut update = applied.clone();
            edit(&mut update);
            assert!(
                tracked.non_motion_blocks_changed(&update, true, scoped(1), None),
                "a changed {what} must refresh the components"
            );
        }
        assert!(
            tracked.non_motion_blocks_changed(&applied, false, scoped(7), None),
            "linked into another object"
        );
        assert!(
            tracked.non_motion_blocks_changed(&applied, true, scoped(1), Some(2)),
            "now worn"
        );
    }

    /// A build-floater echo made the tracked values the edited ones, so the
    /// simulator's confirming update compares equal to them; the echo flag is
    /// what still lets that update through to the scene's components.
    #[test]
    fn a_local_echo_lets_an_equal_update_through() {
        let applied = fixture_object(pcode::PRIMITIVE);
        let mut state = ObjectState::default();
        let id = scoped(1);
        let _replaced = state.insert_tracked(id, tracked_from(&applied));
        state.apply_local_material_edit(&id, 3);
        let mut confirmed = applied;
        confirmed.material = 3;
        assert_eq!(
            state
                .objects()
                .get(&id)
                .map(|tracked| tracked.non_motion_blocks_changed(&confirmed, true, id, None)),
            Some(true)
        );
    }

    /// The shape fingerprint ignores a plain prim's scale (it rides the
    /// geometry holder), rebuilds a grass clump on a resize of 1 mm or more,
    /// and rebuilds a flexi prim on its softness alone, not on its live
    /// tension or gravity.
    #[test]
    fn the_fingerprint_rebuilds_only_on_geometry_inputs() {
        let prim = fixture_object(pcode::PRIMITIVE);
        let mut resized = prim.clone();
        resized.scale.x = 7.0;
        assert_eq!(ShapeFingerprint::of(&prim), ShapeFingerprint::of(&resized));

        let grass = fixture_object(pcode::GRASS);
        let mut nudged = grass.clone();
        nudged.scale.x += 0.000_4;
        let mut grown = grass.clone();
        grown.scale.x += 0.002;
        assert_eq!(ShapeFingerprint::of(&grass), ShapeFingerprint::of(&nudged));
        assert_ne!(ShapeFingerprint::of(&grass), ShapeFingerprint::of(&grown));

        let flexi = |softness: u8, tension: f32| {
            let mut object = fixture_object(pcode::PRIMITIVE);
            object.extra.flexible = Some(FlexibleData {
                softness,
                tension,
                air_friction: 2.0,
                gravity: 0.3,
                wind_sensitivity: 0.0,
                user_force: Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            });
            ShapeFingerprint::of(&object)
        };
        assert_eq!(flexi(2, 1.0), flexi(2, 5.0));
        assert_ne!(flexi(2, 1.0), flexi(3, 1.0));
        assert_ne!(flexi(2, 1.0), ShapeFingerprint::of(&prim));
    }

    /// `@setcam_textures` redraws every volume with faces that is not worn:
    /// an attachment, its linked children and a HUD are left alone, as are an
    /// object with nothing drawn and anything not a volume; each mark is consumed once, and a removed
    /// object forgets its mark.
    #[test]
    fn only_unworn_objects_with_faces_are_marked_for_a_retexture() {
        let mut fixture = Fixture::new();
        let worn = fixture.track(10, 10, Some(2));
        let worn_child = fixture.track(11, 10, None);
        let hud = fixture.track(12, 12, Some(HUD_POINT));
        let root = fixture.track(20, 20, None);
        let child = fixture.track(21, 20, None);
        let bare = fixture.track(30, 30, None);
        let avatar = fixture.track(40, 40, None);
        fixture.make_avatar(avatar);
        for scoped in [worn, worn_child, hud, root, child, avatar] {
            fixture.give_face(scoped);
        }
        assert!(fixture.state.is_worn(worn_child));
        assert!(!fixture.state.is_worn(child));

        let mut marked = fixture.state.mark_retexture_unworn();
        marked.sort_by_key(|scoped| scoped.id);
        assert_eq!(marked, vec![root, child]);
        assert!(!fixture.state.take_retexture(bare));
        assert!(!fixture.state.take_retexture(worn));
        assert!(fixture.state.take_retexture(root));
        assert!(!fixture.state.take_retexture(root), "a mark is taken once");

        let _removed =
            fixture.with_commands(|state, commands| state.remove_object(child, commands));
        assert!(
            !fixture.state.take_retexture(child),
            "a removed object forgets its mark"
        );
    }
}
