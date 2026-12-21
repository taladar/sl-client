//! The PBR (GLTF 2.0) render-material pipeline (P27.1): fetch each face's
//! `AT_MATERIAL` asset, decode it into a [`GltfMaterial`], and map it onto the
//! face's Bevy [`StandardMaterial`], sourcing each referenced texture through the
//! shared [`TextureManager`].
//!
//! A prim face references a base PBR material by asset id in its object's
//! `LLRenderMaterialParams` (`sl_proto::RenderMaterialRef`, decoded onto the
//! object's [`ObjectRenderMaterials`] holder). [`register_pbr_materials`] joins
//! each newly-spawned face to that holder to discover its material id and hand
//! the face's material handle to the [`MaterialManager`]. The manager fetches the
//! asset over the `ViewerAsset` capability (its own [`AssetStore`], like the
//! wearable / animation asset pipelines), decodes it with `sl_material`, and —
//! once parsed — patches the face material's PBR scalars (base colour, metallic /
//! roughness, emissive, alpha mode, double-sided) and requests its texture maps.
//! When a map decodes, [`apply_pbr_textures`] uploads it in the right colour
//! space (sRGB base colour / emissive, linear normal / metallic-roughness) and
//! drops it into the material's matching slot.
//!
//! Per-face GLTF material **overrides** (P27.2) — the sparse deltas the simulator
//! pushes in a GLTF material-override `GenericStreamingMessage` — are layered on
//! top of this base material by [`apply_material_overrides`]. Each registered face
//! is tracked by its scoped-object + face-index key so an override addressed to it
//! can be found and the face recomposed (`recompose_face`): the decoded base
//! material with the override folded on, re-applied to the face's
//! [`StandardMaterial`].
//!
//! Mirrors the structure of the avatar layer's `AnimationManager` /
//! `WearableAssetManager` for the fetch/decode/cache half.

use core::ops::Mul as _;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::render_resource::Face;
use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use sl_client_bevy::{
    AssetCacheLimits, AssetKey, AssetStore, AssetType, BevyAssetFetcher, BlobFetcher,
    CAP_VIEWER_ASSET, DecodedTexture, GateStats, GltfAlphaMode, GltfMaterial, GltfTexture,
    GltfTextureTransform, MaterialOverride, Priority, ScopedObjectId, SlCapabilities, SlEvent,
    SlSessionEvent, StoreStats, TextureFace, TextureKey, TextureUpload, Uuid, parse_material_asset,
    parse_material_override, upload_decoded,
};

use crate::legacy_materials::{LegacyMaterialManager, preview_legacy_material};
use crate::material_cache::SharedFaceMaterial;
use crate::objects::{
    FaceTextureDebug, ForcedFaceTexture, PrimFaceEntity, SceneObject, TransparencyCulled,
    drawn_face, is_fully_transparent,
};
use crate::textures::{
    DerivedImage, FaceStores, FaceStoresParam, TextureAlpha, TextureApplyBudget, TextureDecoded,
    TextureManager, compose_face_material, refresh_derived_images, release_failed_textures,
};
use sl_viewer_kit::face_material::{
    FaceMaterial, MAP_FLAG_EMISSIVE, MAP_FLAG_MR, MAP_FLAG_NORMAL, MAP_FLAG_SPEC, SL_FACE_MODE_PBR,
};
use sl_viewer_world_api::DecodedTextures;
use sl_viewer_world_api::ObjectState;
use sl_viewer_world_api::{EditToolState, MatModeState, SelectionSet, TERRAIN_BOOST_PRIORITY};

/// A face-material identity: the scoped object id and its Linden face index — the
/// key both a registered face material and an incoming per-face GLTF override
/// (P27.2) are addressed by.
type FaceKey = (ScopedObjectId, u8);

/// The fetch priority PBR material texture maps are requested at: a modest boost
/// (like a terrain detail texture), so a material's maps load at full resolution
/// rather than starved behind the pixel-area-ranked diffuse faces. They are not
/// pixel-area LOD managed — the render-priority driver ranks a face's *diffuse*
/// texture, not the material maps behind it.
const MATERIAL_TEXTURE_PRIORITY: Priority = TERRAIN_BOOST_PRIORITY;

/// The tracing target of the glTF transparency cull: one line per face the gate
/// takes out of every draw pass.
///
/// Off by default; turn it on with
/// `RUST_LOG=info,sl_viewer::transparency_cull=debug` to see what the gate hid on
/// a region — a silent "stop drawing this" is otherwise indistinguishable from a
/// fetch, a decode or a build that never produced the face at all.
pub const TRANSPARENCY_CULL_LOG_TARGET: &str = "sl_viewer::transparency_cull";

/// The GLTF override-null texture sentinel (all-`f`), treated like the nil id as
/// "no texture" so it is neither fetched nor parked (mirrors the diffuse
/// pipeline's `GLTF_OVERRIDE_NULL_UUID`).
const GLTF_OVERRIDE_NULL_UUID: Uuid = Uuid::from_u128(u128::MAX);

/// Whether a texture id names an actual fetchable texture (not the nil id or the
/// override-null sentinel).
fn is_fetchable_texture(id: TextureKey) -> bool {
    let uuid = id.uuid();
    !uuid.is_nil() && uuid != GLTF_OVERRIDE_NULL_UUID
}

/// The per-face GLTF render-material asset references decoded from an object's
/// `LLRenderMaterialParams` (`sl_proto::RenderMaterialRef`), attached to the
/// object's **geometry holder** entity (the parent of its face entities) so
/// [`register_pbr_materials`] can look up a face's material id by its face index.
/// Present only on objects that carry at least one PBR material.
#[derive(Component, Debug, Clone)]
pub struct ObjectRenderMaterials {
    /// The scoped id of the object owning these faces — the key a per-face GLTF
    /// override (P27.2) is addressed by, so a registered face can be found again
    /// when its override arrives.
    pub(crate) scoped_id: ScopedObjectId,
    /// `(face index, material asset id)` pairs, straight from the object's
    /// `render_material` extra-params block.
    pub faces: Vec<(u8, Uuid)>,
}

/// Which PBR texture slot of a [`StandardMaterial`] a fetched map fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PbrSlot {
    /// The base-colour (albedo) texture, sRGB-encoded (decoded by the face shader).
    BaseColor,
    /// The packed metallic-roughness (ORM) texture, sampled linear; also drives
    /// the occlusion slot (Bevy reads occlusion from its red channel).
    MetallicRoughness,
    /// The tangent-space normal map, sampled linear.
    Normal,
    /// The emissive texture, sRGB-encoded (decoded by the face shader).
    Emissive,
}

impl PbrSlot {
    /// The four slots, in the order [`GltfMaterial`] carries their textures.
    const ALL: [Self; 4] = [
        Self::BaseColor,
        Self::MetallicRoughness,
        Self::Normal,
        Self::Emissive,
    ];

    /// Whether this slot's texture is sRGB-encoded (base colour / emissive) as
    /// opposed to linear (normal / metallic-roughness).
    const fn is_srgb(self) -> bool {
        matches!(self, Self::BaseColor | Self::Emissive)
    }

    /// This slot's texture reference on a decoded [`GltfMaterial`].
    const fn texture(self, material: &GltfMaterial) -> Option<GltfTexture> {
        match self {
            Self::BaseColor => material.base_color_texture,
            Self::MetallicRoughness => material.metallic_roughness_texture,
            Self::Normal => material.normal_texture,
            Self::Emissive => material.emissive_texture,
        }
    }

    /// The **fetchable** texture this slot names on `material`, or `None` when it
    /// names none (or a non-fetchable sentinel / nil id). `None` means "clear the
    /// slot": a PBR render material supersedes the face's Blinn-Phong layer, so a
    /// slot the material does not define shows the PBR factor alone, never a
    /// leftover legacy texture.
    fn fetchable_texture(self, material: &GltfMaterial) -> Option<TextureKey> {
        match self.texture(material) {
            Some(GltfTexture { id, .. }) if is_fetchable_texture(id) => Some(id),
            _ => None,
        }
    }

    /// The extension `map_flags` bit that gates re-sampling this slot's map, or
    /// `None` for the base-colour slot (which stays in the base material).
    const fn flag(self) -> Option<u32> {
        match self {
            Self::BaseColor => None,
            Self::MetallicRoughness => Some(MAP_FLAG_MR),
            Self::Normal => Some(MAP_FLAG_NORMAL),
            Self::Emissive => Some(MAP_FLAG_EMISSIVE),
        }
    }

    /// Clear this slot's texture on a face material. The base-colour texture lives
    /// on the base [`StandardMaterial`]; the normal / metallic-roughness / emissive
    /// maps live on the [`SlFaceExt`] extension, so clearing one resets its
    /// extension handle to the fallback and drops its `map_flags` re-sample bit.
    fn clear(self, material: &mut FaceMaterial) {
        match self {
            Self::BaseColor => material.base.base_color_texture = None,
            Self::MetallicRoughness => {
                material.extension.metallic_roughness_map = Handle::default();
            }
            Self::Normal => material.extension.normal_map = Handle::default(),
            Self::Emissive => material.extension.emissive_map = Handle::default(),
        }
        if let Some(flag) = self.flag() {
            material.extension.params.map_flags &= !flag;
        }
    }
}

/// A pending patch of one PBR texture slot on one face material, waiting for the
/// texture to decode.
#[derive(Debug)]
struct PbrTexturePatch {
    /// The face material to write the uploaded image into.
    material: Handle<FaceMaterial>,
    /// The slot the image fills.
    slot: PbrSlot,
}

/// The two facts about the face *entity* a registration carries beside its
/// material: which entity it is, and the texture-entry glow that can rescue it
/// from the transparency cull. Passed as one value so registering a face does
/// not grow two more positional arguments at every call site.
#[derive(Debug, Clone, Copy)]
struct FaceIdentity {
    /// The face entity the composed material is worn by.
    entity: Entity,
    /// The face's texture-entry glow (`TextureFace::glow`).
    glow: f32,
    /// The texture `@setcam_textures` draws the face with
    /// ([`ForcedFaceTexture`]), which takes the base-colour slot of its glTF
    /// material too (the reference's `setAllObjectPBRDefaultTextures`).
    forced: Option<TextureKey>,
}

impl FaceIdentity {
    /// The identity of face `entity` with texture-entry `glow` and the
    /// [`ForcedFaceTexture`] it was built with, if any.
    fn new(entity: Entity, glow: f32, forced: Option<&ForcedFaceTexture>) -> Self {
        Self {
            entity,
            glow,
            forced: forced.map(|ForcedFaceTexture(texture)| *texture),
        }
    }
}

/// One registered PBR face as [`MaterialManager::pbr_faces`] reports it.
#[derive(Debug, Clone)]
pub struct PbrFaceView {
    /// The object the face belongs to.
    pub scoped: ScopedObjectId,
    /// The face's Linden face index.
    pub face: u8,
    /// The base GLTF material asset the face renders.
    pub material: AssetKey,
    /// Where that asset's fetch and decode stand.
    pub status: MaterialStatus,
    /// The asset decoded, once it is.
    pub decoded: Option<GltfMaterial>,
    /// Whether a per-face override is layered on the base material.
    pub overridden: bool,
    /// Whether the face shows its Blinn-Phong layer for the build tool's
    /// Material mode instead of its PBR material (FIRE-35138).
    pub hidden: bool,
    /// The face's material, which the composition is written into.
    pub handle: Handle<FaceMaterial>,
}

/// A registered PBR face material: which base material asset feeds it, the
/// material handle to patch, and the face's own (texture-entry) UV placement to
/// recompose each material's `KHR_texture_transform` onto.
#[derive(Debug)]
struct FaceSlot {
    /// The base GLTF material asset id this face renders (before any override).
    material_id: AssetKey,
    /// The face's [`StandardMaterial`] handle, re-patched on each recomposition.
    handle: Handle<FaceMaterial>,
    /// The face's diffuse (texture-entry) `uv_transform`, captured at registration
    /// before any material composition, so recomposition never double-applies the
    /// base-colour `KHR_texture_transform`.
    base_uv: Affine2,
    /// The face **entity**, so the fully-transparent verdict this face's composed
    /// material implies can be written onto its `Visibility`
    /// ([`apply_pbr_face_visibility`]). A material handle addresses a material,
    /// not the thing wearing it, and an interned handle is shared by several
    /// faces, so the entity has to be carried here.
    entity: Entity,
    /// The face's texture-entry glow, the one term of the transparency gate that
    /// stays a *legacy* fact for a PBR face: the reference rescues a zero-alpha
    /// face from the cull when it glows, whichever material decides its alpha.
    /// Captured with the rest of the face's texture entry, and refreshed on every
    /// (re)build, since a texture-entry change re-tessellates.
    glow: f32,
    /// The texture `@setcam_textures` puts in the base-colour slot, captured
    /// from the face at registration; a change of it rebuilds the face, which
    /// registers it again.
    forced: Option<TextureKey>,
}

/// Where one material asset's fetch and decode stand
/// ([`MaterialManager::material_status`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialStatus {
    /// Fetched and decoded: [`MaterialManager::decoded_material`] has it.
    Decoded,
    /// Being fetched or decoded, or waiting for the `ViewerAsset` capability.
    Loading,
    /// The fetch or the decode failed; it is not retried.
    Unavailable,
    /// Nobody has asked for it.
    Unrequested,
}

/// The PBR material fetch/decode/apply pipeline: an [`AssetStore`] over the
/// `ViewerAsset` capability for `AT_MATERIAL` assets, the in-flight fetch tasks,
/// the decoded materials, and the bookkeeping tying face materials to the assets,
/// per-face overrides, and texture maps they wait on.
#[derive(Debug, Resource)]
pub struct MaterialManager {
    /// The generic-asset store doing the `ViewerAsset` fetch, dedupe, off-thread
    /// work, and on-disk caching of material asset bytes.
    store: AssetStore,
    /// The store's HTTP fetcher, kept so its `ViewerAsset` capability URL can be
    /// refreshed on a region change.
    fetcher: Arc<BevyAssetFetcher>,
    /// The background fetch+decode task per material id, polled by
    /// [`poll_materials`]; presence means "already being resolved".
    inflight: HashMap<AssetKey, Task<Option<GltfMaterial>>>,
    /// Successfully decoded materials by id, shared across every face using the
    /// material so it is fetched and decoded once.
    decoded: HashMap<AssetKey, GltfMaterial>,
    /// Each registered PBR face by its scoped-object + face-index key, recomposed
    /// whenever its base material decodes or its override changes.
    face_slots: HashMap<FaceKey, FaceSlot>,
    /// Per-face GLTF material overrides (P27.2), layered on the base material at
    /// recomposition; absent for a face with no override.
    overrides: HashMap<FaceKey, MaterialOverride>,
    /// Material ids whose fetch / decode failed, so they are not retried forever
    /// (the parked faces keep their diffuse material).
    unavailable: HashSet<AssetKey>,
    /// Material ids requested before the region's `ViewerAsset` capability was
    /// known, held until `retry_pending` re-issues them.
    pending_cap: HashSet<AssetKey>,
    /// Uploaded PBR-slot images by `(texture id, srgb)` — a texture used in two
    /// colour spaces (e.g. base colour on one material, a linear map on another)
    /// is uploaded once per space.
    images: HashMap<(TextureKey, bool), DerivedImage>,
    /// Material-slot patches parked on a texture id, applied once it decodes.
    texture_pending: HashMap<TextureKey, Vec<PbrTexturePatch>>,
    /// Face keys whose override was set locally by the build tool
    /// ([`apply_local_override`](Self::apply_local_override)) and still need a
    /// recompose — so an edit shows immediately, before the simulator echoes it.
    local_recompose: Vec<FaceKey>,
    /// Faces whose PBR material is currently **hidden** so they render their
    /// Blinn-Phong layer instead — the FIRE-35138 build-tool behaviour: a face in
    /// a selected linkset while the build tool's Texture tab is on the Blinn-Phong
    /// (Material) mode. A hidden face's PBR (re)composition is suppressed
    /// (`recompose_face` is a no-op for it) so a late-arriving material / override
    /// / texture map does not overwrite the Blinn-Phong preview; it is restored to
    /// PBR when it leaves the set. Maintained by [`apply_blinn_phong_hide`].
    hidden: HashSet<FaceKey>,
    /// Faces whose **transparency verdict** changed and still need it written onto
    /// their `Visibility`, drained by [`apply_pbr_face_visibility`]: the face key,
    /// its entity, and whether it draws. The key rides along only so the cull can
    /// name the object it hid — an entity id says nothing to someone looking at a
    /// prim that vanished.
    ///
    /// A queue rather than a direct write because every path that can change the
    /// verdict — a material decoding, an override arriving, a face reverting to
    /// Blinn-Phong, the FIRE-35138 preview hiding one — is reached from a
    /// `&mut MaterialManager` with no access to the world, and re-deriving the
    /// verdict per frame from the composed materials instead would mean scanning
    /// every face entity (a material recomposed in place marks nothing changed).
    visibility: Vec<(FaceKey, Entity, bool)>,
}

impl FromWorld for MaterialManager {
    /// [`MaterialManager::new`] over the world's material cache
    /// ([`ViewerPaths`](sl_viewer_platform::paths::ViewerPaths)).
    fn from_world(world: &mut World) -> Self {
        Self::new(sl_viewer_platform::paths::ViewerPaths::of(world).asset_cache("materialcache"))
    }
}

/// The one face a [`MaterialManager::preview_face_material`] call acts on: which
/// face, the material previewed on it, and the three things either composition
/// path reads off it.
#[derive(Clone, Copy, Debug)]
pub struct PreviewedFace<'a> {
    /// The face being previewed.
    pub key: FaceKey,
    /// The material asset shown on it (the nil id reverts).
    pub id: AssetKey,
    /// The face's material handle, written in place.
    pub handle: &'a Handle<FaceMaterial>,
    /// The diffuse UV placement a newly registered face keeps.
    pub base_uv: Affine2,
    /// The face entity, recorded with a new registration.
    pub entity: Entity,
    /// The face's `TextureEntry` value, which the Blinn-Phong revert recomposes
    /// from and whose glow a new registration keeps.
    pub texture_face: &'a TextureFace,
    /// The texture `@setcam_textures` draws the face with
    /// ([`ForcedFaceTexture`]), if any: it stands in for the texture entry's
    /// in the revert, and for the base colour of the material shown.
    pub forced: Option<TextureKey>,
}

impl MaterialManager {
    /// Build the manager over a fresh [`BevyAssetFetcher`], backed by the on-disk
    /// `cache` when it has a directory that opens (falling back to an
    /// in-memory-only store).
    #[must_use]
    pub fn new(cache: sl_viewer_platform::paths::DiskCache) -> Self {
        let fetcher = Arc::new(BevyAssetFetcher::new());
        let store = build_asset_store(&fetcher, cache);
        Self {
            store,
            fetcher,
            inflight: HashMap::new(),
            decoded: HashMap::new(),
            face_slots: HashMap::new(),
            overrides: HashMap::new(),
            unavailable: HashSet::new(),
            pending_cap: HashSet::new(),
            images: HashMap::new(),
            texture_pending: HashMap::new(),
            local_recompose: Vec::new(),
            hidden: HashSet::new(),
            visibility: Vec::new(),
        }
    }

    /// Apply a build-tool edit to a face's override locally — set (or clear) the
    /// override and queue the face for recompose — so the edit is visible at once
    /// (the swatch, and the prim once its base material has decoded) without
    /// waiting for the simulator's echo. The echo later re-applies the same
    /// override idempotently.
    pub fn apply_local_override(
        &mut self,
        scoped: ScopedObjectId,
        face: u8,
        over: &MaterialOverride,
    ) {
        let key = (scoped, face);
        if over.is_empty() {
            let _removed = self.overrides.remove(&key);
        } else {
            let _prev = self.overrides.insert(key, *over);
        }
        self.local_recompose.push(key);
    }

    /// Register a PBR face material (its base material id, handle, and the face's
    /// diffuse UV placement) and ensure the base asset is being fetched. Replaces
    /// any prior registration for the same face (an object re-tessellation).
    fn register(
        &mut self,
        key: FaceKey,
        id: AssetKey,
        handle: Handle<FaceMaterial>,
        base_uv: Affine2,
        face: FaceIdentity,
    ) {
        if id.uuid().is_nil() {
            return;
        }
        debug!(
            "render material {} registered on {} face {} (entity {}, handle {:?})",
            id.uuid(),
            key.0,
            key.1,
            face.entity,
            handle.id()
        );
        let _prev = self.face_slots.insert(
            key,
            FaceSlot {
                material_id: id,
                handle,
                base_uv,
                entity: face.entity,
                glow: face.glow,
                forced: face.forced,
            },
        );
        self.request(id);
    }

    /// Register or refresh a face's PBR base material on a **material (re)assignment
    /// to an existing prim** — its object's [`ObjectRenderMaterials`] changed
    /// without a re-tessellation (the build tool / an in-world retexture), so the
    /// face entity is not freshly spawned and [`register_pbr_materials`] never sees
    /// it. Updates the face's base material id, capturing its diffuse UV placement
    /// **only on first registration** so a later change never re-reads the
    /// already-composed handle and double-applies a `KHR_texture_transform`; ensures
    /// the asset is fetched. Returns whether the material actually changed, so the
    /// caller recomposes only then — a moving prim's per-update
    /// `ObjectRenderMaterials` refresh then costs a lookup, not a recomposition.
    fn refresh_face_material(
        &mut self,
        key: FaceKey,
        id: AssetKey,
        handle: &Handle<FaceMaterial>,
        base_uv: Affine2,
        face: FaceIdentity,
    ) -> bool {
        if id.uuid().is_nil() {
            return false;
        }
        debug!(
            "render material {} assigned to {} face {} (entity {}, handle {:?}, slot handle {:?})",
            id.uuid(),
            key.0,
            key.1,
            face.entity,
            handle.id(),
            self.face_slots.get(&key).map(|slot| slot.handle.id())
        );
        if let Some(slot) = self.face_slots.get_mut(&key) {
            if slot.material_id == id && slot.forced == face.forced {
                return false;
            }
            slot.material_id = id;
            slot.forced = face.forced;
        } else {
            let _prev = self.face_slots.insert(
                key,
                FaceSlot {
                    material_id: id,
                    handle: handle.clone(),
                    base_uv,
                    entity: face.entity,
                    glow: face.glow,
                    forced: face.forced,
                },
            );
        }
        self.request(id);
        true
    }

    /// **Live-preview** a render material on a face while the user browses the
    /// *Pick: Material* picker (the reference's `setGLTFRenderMaterial` preview,
    /// applied on each picker selection before OK): show `id` on the face now, with
    /// no wire send. A non-nil `id` composes it as the face's base PBR material
    /// (registering the face if it had none); the **nil** id — the picker's revert
    /// of a face that had no material — drops the registration and recomposes the
    /// face's Blinn-Phong layer, so cancelling the picker restores the prim.
    ///
    /// The captured diffuse `base_uv` is used only when the face is newly
    /// registered (a face already carrying a material keeps its stored placement),
    /// so re-previewing never double-applies a `KHR_texture_transform`. The eventual
    /// OK sends the assignment for real; the simulator's echo then reconciles
    /// idempotently ([`register_changed_render_materials`]).
    pub fn preview_face_material(&mut self, face: &PreviewedFace, stores: &mut FaceStores) {
        let &PreviewedFace {
            key,
            id,
            handle,
            base_uv,
            entity,
            texture_face,
            forced,
        } = face;
        if id.uuid().is_nil() {
            // Revert a face that had no material back to its Blinn-Phong layer.
            let _reverted = self.revert_face_to_diffuse(key, handle, texture_face, stores);
            return;
        }
        match self.face_slots.get_mut(&key) {
            Some(slot) => {
                if slot.material_id == id {
                    return;
                }
                slot.material_id = id;
                slot.forced = forced;
            }
            None => {
                let _prev = self.face_slots.insert(
                    key,
                    FaceSlot {
                        material_id: id,
                        handle: handle.clone(),
                        base_uv,
                        entity,
                        glow: texture_face.glow,
                        forced,
                    },
                );
            }
        }
        self.request(id);
        recompose_face(self, stores.manager, stores.materials, key);
    }

    /// Drop a face's PBR render material and recompose its Blinn-Phong / diffuse
    /// layer — the reference viewer reverting a face to its `TextureEntry`
    /// appearance once its `getGLTFRenderMaterial` is cleared. Clears the face's
    /// slot, any per-face override, its hidden-for-preview mark, and any parked
    /// texture patches, then composes its diffuse material. Returns whether the
    /// face actually had a PBR slot (so the caller re-registers its legacy
    /// specular/normal material only for a real revert). Used by the picker's
    /// nil-id revert ([`preview_face_material`]) and Phase 3's in-world clear
    /// ([`revert_removed_render_materials`]). The diffuse layer is drawn with the
    /// texture `@setcam_textures` forced onto the face when it registered, if
    /// any, in place of `texture_face`'s own.
    pub(crate) fn revert_face_to_diffuse(
        &mut self,
        key: FaceKey,
        handle: &Handle<FaceMaterial>,
        texture_face: &TextureFace,
        stores: &mut FaceStores,
    ) -> bool {
        let _hidden = self.hidden.remove(&key);
        let _over = self.overrides.remove(&key);
        let Some(removed) = self.face_slots.remove(&key) else {
            return false;
        };
        // The face is a legacy face again, so its transparency verdict is the
        // legacy one — the tint alpha it was built with. Handing it back
        // explicitly matters: the PBR verdict may have hidden it (or, just as
        // much, shown a face the tint would have culled), and nothing else
        // rewrites the visibility of a face that is not re-tessellated.
        self.visibility
            .push((key, removed.entity, !is_fully_transparent(texture_face)));
        for slot in PbrSlot::ALL {
            drop_texture_patches(self, handle, slot);
        }
        compose_face_material(
            handle,
            &drawn_face(texture_face, removed.forced.map(ForcedFaceTexture).as_ref()),
            stores,
            MATERIAL_TEXTURE_PRIORITY,
            TextureAlpha::Mask,
        );
        true
    }

    /// The decoded GLTF material for `id`, if its `ViewerAsset` fetch/decode has
    /// succeeded — a read-only lookup for the Texture tab's PBR channel display
    /// (`sl_viewer_edit::edit_material`).
    #[must_use]
    pub fn decoded_material(&self, id: AssetKey) -> Option<&GltfMaterial> {
        self.decoded.get(&id)
    }

    /// Where material asset `id`'s fetch and decode stand — the reference's
    /// `isLoaded` / `isFetching` pair, which the region terrain tab's Apply
    /// needs to tell "not loaded yet" from "failed to load"
    /// (`sl_viewer_places::about_region`).
    #[must_use]
    pub fn material_status(&self, id: AssetKey) -> MaterialStatus {
        if self.decoded.contains_key(&id) {
            MaterialStatus::Decoded
        } else if self.unavailable.contains(&id) {
            MaterialStatus::Unavailable
        } else if self.inflight.contains_key(&id) || self.pending_cap.contains(&id) {
            MaterialStatus::Loading
        } else {
            MaterialStatus::Unrequested
        }
    }

    /// Ensure material asset `id` is being fetched + decoded so
    /// [`decoded_material`](Self::decoded_material) can later return it — the
    /// material-swatch **sphere preview** ([`crate::material_preview`]) uses this to
    /// resolve a material chosen by asset id (in the picker) into a
    /// [`GltfMaterial`]. Idempotent, and parked until the `ViewerAsset` cap is known.
    pub fn request_material(&mut self, id: AssetKey) {
        self.request(id);
    }

    /// Shade an **arbitrary** [`StandardMaterial`] (a material-preview sphere, not a
    /// prim face) with an effective [`GltfMaterial`]: write its scalar / factor
    /// fields and (re)request its texture maps into the shared texture-patch queue,
    /// which [`apply_pbr_textures`] fills as each map decodes. The preview sphere
    /// has no per-face UV placement, so the identity affine is used ([`base` and
    /// `effective` are the same material — the sphere shows the material itself, not
    /// a face's base + override composition, which the caller has already folded).
    pub(crate) fn apply_preview(
        &mut self,
        textures: &mut TextureManager,
        materials: &mut Assets<FaceMaterial>,
        handle: &Handle<FaceMaterial>,
        material: &GltfMaterial,
    ) {
        // Clear every slot first, dropping any parked patches still targeting this
        // handle from the previous material: `request_material_textures` clears a
        // slot the material does not name, but for a slot it *does* name it parks a
        // fresh patch without first dropping a stale one, so a reused preview sphere
        // would otherwise keep the prior material's map on a re-used slot.
        for slot in PbrSlot::ALL {
            drop_texture_patches(self, handle, slot);
            if let Some(mut standard) = materials.get_mut(handle) {
                slot.clear(&mut standard);
            }
        }
        apply_material_scalars(materials, handle, material, Affine2::IDENTITY);
        request_material_textures(self, textures, materials, handle, material);
    }

    /// The per-face GLTF override layered on the base material, if the face has
    /// one — the starting point the Texture tab's PBR transform editor amends
    /// before re-sending (`sl_viewer_edit::edit_material`).
    #[must_use]
    pub fn face_override(&self, scoped: ScopedObjectId, face: u8) -> Option<MaterialOverride> {
        self.overrides.get(&(scoped, face)).copied()
    }

    /// Every registered PBR face: which base material asset it renders, where
    /// that asset's fetch and decode stand, whether an override is layered on
    /// it, and the material handle its composition is written into — what the
    /// automation's materials probe reports, so a test can tell "the asset never
    /// arrived" from "it arrived and was not drawn".
    pub fn pbr_faces(&self) -> impl Iterator<Item = PbrFaceView> + '_ {
        self.face_slots
            .iter()
            .map(|(&(scoped, face), slot)| PbrFaceView {
                scoped,
                face,
                material: slot.material_id,
                status: self.material_status(slot.material_id),
                decoded: self.decoded.get(&slot.material_id).copied(),
                overridden: self.overrides.contains_key(&(scoped, face)),
                hidden: self.hidden.contains(&(scoped, face)),
                handle: slot.handle.clone(),
            })
    }

    /// Spawn a background fetch+decode of material `id` if it is not already
    /// decoded, in flight, or known unavailable. Parked until the `ViewerAsset`
    /// cap is known if it is not (re-issued by `retry_pending`).
    pub fn request(&mut self, id: AssetKey) {
        if self.decoded.contains_key(&id)
            || self.inflight.contains_key(&id)
            || self.unavailable.contains(&id)
        {
            return;
        }
        if !self.fetcher.has_cap_url() {
            let _inserted = self.pending_cap.insert(id);
            return;
        }
        let _removed = self.pending_cap.remove(&id);
        let store = self.store.clone();
        let task = IoTaskPool::get().spawn(async move {
            // Both the blocking HTTP fetch and the LLSD/glTF decode run on this
            // IoTaskPool thread, so the render thread never touches material bytes.
            match store.get(id, AssetType::Material).await {
                Ok(entry) => match entry.data() {
                    Some(bytes) => match parse_material_asset(&bytes) {
                        Ok(material) => Some(material),
                        Err(error) => {
                            warn!("decoding material {}: {error}", id.uuid());
                            None
                        }
                    },
                    None => {
                        warn!("material {} came back with no data", id.uuid());
                        None
                    }
                },
                Err(error) => {
                    warn!("fetching material {}: {error}", id.uuid());
                    None
                }
            }
        });
        let _prev = self.inflight.insert(id, task);
    }

    /// A point-in-time snapshot of the glTF-material fetch/decode pipeline, for
    /// the F3 diagnostics overlay: entry counts bucketed by stage plus the
    /// cumulative disk-cache-hit / GC counters. Delegates to the wrapped
    /// [`AssetStore`] — distinct from the interned `FaceMaterial` cache the
    /// overlay shows as `mat`.
    #[must_use]
    pub fn stats(&self) -> StoreStats {
        self.store.stats()
    }

    /// A point-in-time snapshot of the material store's admission gate: its
    /// concurrency capacity, in-flight slots, and queued waiters.
    #[must_use]
    pub fn gate_stats(&self) -> GateStats {
        self.store.gate_stats()
    }

    /// How many fetches / slot patches are parked outside the store's own
    /// accounting: material ids held for the `ViewerAsset` capability that is not
    /// up yet (see `pending_cap`), plus material-slot patches
    /// parked on a texture id that has not decoded yet (see
    /// `texture_pending`). Shown on the pipeline overlay
    /// so it does not report "nothing left to load" while such work is still
    /// outstanding.
    pub fn deferred_count(&self) -> usize {
        self.pending_cap
            .len()
            .saturating_add(self.texture_pending.values().map(Vec::len).sum::<usize>())
    }

    /// Point the store's fetcher at the region's current `ViewerAsset` URL.
    fn set_cap_url(&self, url: Option<String>) {
        self.fetcher.set_cap_url(url);
    }

    /// Re-issue any material fetches parked before the `ViewerAsset` capability
    /// was known. A no-op while the cap is unset or nothing is parked.
    fn retry_pending(&mut self) {
        if self.pending_cap.is_empty() || !self.fetcher.has_cap_url() {
            return;
        }
        let pending: Vec<AssetKey> = self.pending_cap.drain().collect();
        for id in pending {
            self.request(id);
        }
    }

    /// Move every material previously marked [`unavailable`](Self::unavailable) back
    /// into the parked set so the next `retry_pending`
    /// re-fetches it. Called on a capability refresh (a region cross / reconnect):
    /// a material marked unavailable by a *post-cap* transient failure — a
    /// `ViewerAsset` 503, or an in-flight fetch caught by the region-cross URL swap —
    /// would otherwise leave its faces on the neutral white default for the rest of
    /// the session. Re-arming on a cap refresh (rather than every frame) bounds the
    /// re-attempts to region changes, so a genuinely-absent material is not hammered.
    fn rearm_unavailable(&mut self) {
        if self.unavailable.is_empty() {
            return;
        }
        let failed: Vec<AssetKey> = self.unavailable.drain().collect();
        for id in failed {
            let _inserted = self.pending_cap.insert(id);
        }
    }

    /// The uploaded PBR-slot [`Image`] for `id` in the requested colour space,
    /// uploading it from `decoded` on first use and caching it.
    fn slot_image(
        &mut self,
        images: &mut Assets<Image>,
        id: TextureKey,
        srgb: bool,
        decoded: &Arc<DecodedTexture>,
    ) -> Handle<Image> {
        if let Some(derived) = self.images.get(&(id, srgb)) {
            return derived.handle.clone();
        }
        let handle = images.add(upload_decoded(decoded, pbr_map_upload(srgb)));
        let _inserted = self
            .images
            .insert((id, srgb), DerivedImage::new(handle.clone(), decoded));
        handle
    }
}

/// Build an [`AssetStore`] over `fetcher`, disk-backed when the cache opens and
/// in-memory only otherwise (a cache failure must never wedge the viewer).
fn build_asset_store(
    fetcher: &Arc<BevyAssetFetcher>,
    cache: sl_viewer_platform::paths::DiskCache,
) -> AssetStore {
    let concrete = Arc::clone(fetcher);
    let fetcher: Arc<dyn BlobFetcher> = concrete;
    if let Some(dir) = cache.dir {
        match AssetStore::new(
            Arc::clone(&fetcher),
            Some(dir),
            AssetCacheLimits {
                max_bytes: cache.max_bytes,
                ..AssetCacheLimits::default()
            },
        ) {
            Ok(store) => return store,
            Err(error) => warn!("material disk cache unavailable ({error}); in-memory only"),
        }
    }
    // The disk-less store cannot fail to open; the loop extracts it without an
    // `unwrap`/`expect` and runs exactly once.
    loop {
        match AssetStore::new(
            Arc::clone(&fetcher),
            None,
            AssetCacheLimits {
                max_bytes: cache.max_bytes,
                ..AssetCacheLimits::default()
            },
        ) {
            Ok(store) => return store,
            Err(error) => warn!("in-memory material store failed to open ({error}); retrying"),
        }
    }
}

/// How a PBR material texture map is uploaded, given whether its slot holds
/// colour: base colour and emissive are pictures the creator authored in sRGB,
/// while the normal and metallic-roughness maps are packed numbers the shader
/// must read verbatim.
const fn pbr_map_upload(srgb: bool) -> TextureUpload {
    if srgb {
        TextureUpload::WORLD_COLOR
    } else {
        TextureUpload::DATA
    }
}

/// Refresh the material store fetcher's `ViewerAsset` capability URL each time the
/// region's capability map is (re)discovered, then re-issue any parked fetches.
pub fn update_material_caps(
    mut capabilities: MessageReader<SlCapabilities>,
    mut manager: ResMut<MaterialManager>,
) {
    let mut caps_refreshed = false;
    for SlCapabilities(map) in capabilities.read() {
        manager.set_cap_url(map.get(CAP_VIEWER_ASSET).cloned());
        caps_refreshed = true;
    }
    // A capability refresh (region cross / reconnect) is a fresh chance for any
    // material a post-cap transient failure had marked permanently unavailable.
    if caps_refreshed {
        manager.rearm_unavailable();
    }
    manager.retry_pending();
}

/// The freshly-built faces [`register_pbr_materials`] registers: each one's
/// entity, its material handle, its face index, the texture entry it was built
/// from (for the glow term of the transparency gate), the texture
/// `@setcam_textures` draws it with (for its base colour) and the geometry
/// holder to look its material id up in. Named because a query of six terms is
/// past what `clippy::type_complexity` accepts inline.
type NewFaces<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static MeshMaterial3d<FaceMaterial>,
        &'static PrimFaceEntity,
        &'static FaceTextureDebug,
        Option<&'static ForcedFaceTexture>,
        &'static ChildOf,
    ),
    (Changed<PrimFaceEntity>, Without<SharedFaceMaterial>),
>;

/// Join each newly-built face entity to its object's [`ObjectRenderMaterials`]
/// holder (its geometry-holder parent), and, when the face's index carries a PBR
/// material, register the face with the [`MaterialManager`] (keyed by its scoped
/// object id + face index) and recompose it — the base material (P27.1) plus any
/// override already received for the face (P27.2). A face with no PBR material
/// keeps its diffuse material.
///
/// "Newly built" is [`Changed<PrimFaceEntity>`], not `Added`: a rebuild
/// re-describes the face entity it already had rather than spawning a new one
/// (`FaceReuse`), so the marker is *written* on every build but only *added* on
/// the first. Registration keyed on `Added` would leave a re-tessellated face
/// registered against the material handle of the geometry it no longer draws.
///
/// A face still marked [`SharedFaceMaterial`] is left alone: composing the glTF
/// material onto its handle would compose it onto every identical face sharing
/// it. The detach net gives such a face a private material at the next frame
/// boundary and writes its [`PrimFaceEntity`] again, which brings it back here
/// on the handle it actually draws.
pub fn register_pbr_materials(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    new_faces: NewFaces,
    holders: Query<&ObjectRenderMaterials>,
) {
    for (entity, material, face, FaceTextureDebug(texture_face), forced, child_of) in &new_faces {
        let Ok(holder) = holders.get(child_of.parent()) else {
            continue;
        };
        let face_index = face.face_id.as_usize();
        let Some(&(face_id, material_id)) = holder
            .faces
            .iter()
            .find(|(index, _id)| usize::from(*index) == face_index)
        else {
            continue;
        };
        // The face's diffuse UV placement, captured before any material
        // composition so recomposition never double-applies a `KHR_texture_transform`.
        let base_uv = materials
            .get(&material.0)
            .map_or(Affine2::IDENTITY, |standard| standard.base.uv_transform);
        let key = (holder.scoped_id, face_id);
        manager.register(
            key,
            AssetKey::from(material_id),
            material.0.clone(),
            base_uv,
            FaceIdentity::new(entity, texture_face.glow, forced),
        );
        recompose_face(&mut manager, &mut textures, &mut materials, key);
    }
}

/// A rigged face's link to the geometry holder of the object it renders.
///
/// A rigged submesh is parented to its skeleton's root rather than to its object's
/// holder, so the parent walk that joins a prim face to its
/// [`ObjectRenderMaterials`] cannot reach it. A bake-on-mesh face carries no link:
/// its appearance is the wearer's bake.
#[derive(Component, Debug, Clone, Copy)]
pub struct RiggedFaceHolder {
    /// The object's geometry holder.
    pub holder: Entity,
    /// The face's glow, for the PBR transparency gate.
    pub glow: f32,
}

/// The rigged faces [`register_rigged_pbr_materials`] joins: each one's
/// entity, material handle, face index, geometry holder and the texture
/// `@setcam_textures` draws it with. Named because the tuple is past what
/// `clippy::type_complexity` accepts inline.
type RiggedFaces<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static MeshMaterial3d<FaceMaterial>,
        &'static PrimFaceEntity,
        &'static RiggedFaceHolder,
        Option<&'static ForcedFaceTexture>,
    ),
>;

/// The private (unshared) faces under a geometry holder that
/// [`register_changed_render_materials`] refreshes: each one's material handle,
/// face index, texture entry and the texture `@setcam_textures` draws it with.
type HolderFaces<'w, 's> = Query<
    'w,
    's,
    (
        &'static MeshMaterial3d<FaceMaterial>,
        &'static PrimFaceEntity,
        &'static FaceTextureDebug,
        Option<&'static ForcedFaceTexture>,
    ),
    Without<SharedFaceMaterial>,
>;

/// Join each rigged face to its object's [`ObjectRenderMaterials`], as
/// [`register_pbr_materials`] and [`register_changed_render_materials`] do for a
/// prim face: a worn PBR mesh commonly has a transparent placeholder for its
/// `TextureEntry` diffuse, so without this it draws nothing at all.
pub fn register_rigged_pbr_materials(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    faces: RiggedFaces,
    fresh: Query<(), (With<RiggedFaceHolder>, Changed<PrimFaceEntity>)>,
    changed_holders: Query<(), Changed<ObjectRenderMaterials>>,
    holders: Query<&ObjectRenderMaterials>,
) {
    if fresh.is_empty() && changed_holders.is_empty() {
        return;
    }
    for (entity, material, face, rigged, forced) in &faces {
        let is_fresh = fresh.contains(entity);
        if !is_fresh && !changed_holders.contains(rigged.holder) {
            continue;
        }
        let Ok(holder) = holders.get(rigged.holder) else {
            continue;
        };
        let face_index = face.face_id.as_usize();
        let Some(&(face_id, material_id)) = holder
            .faces
            .iter()
            .find(|(index, _id)| usize::from(*index) == face_index)
        else {
            continue;
        };
        let key = (holder.scoped_id, face_id);
        let base_uv = materials
            .get(&material.0)
            .map_or(Affine2::IDENTITY, |standard| standard.base.uv_transform);
        let identity = FaceIdentity::new(entity, rigged.glow, forced);
        // A re-bind spawns a new face with a new handle under the same key, which
        // `refresh_face_material` would see as unchanged.
        if is_fresh {
            manager.register(
                key,
                AssetKey::from(material_id),
                material.0.clone(),
                base_uv,
                identity,
            );
        } else if !manager.refresh_face_material(
            key,
            AssetKey::from(material_id),
            &material.0,
            base_uv,
            identity,
        ) {
            continue;
        }
        recompose_face(&mut manager, &mut textures, &mut materials, key);
    }
}

/// (Re)register a face's PBR material when its object's [`ObjectRenderMaterials`]
/// **changes** — a render material assigned to (or changed on) an *existing* prim
/// that does not re-tessellate its faces (the build tool's material assignment, an
/// in-world retexture). [`register_pbr_materials`] only sees freshly-**built**
/// faces (`Changed<PrimFaceEntity>`), so without this a material dropped onto a prim
/// already in the scene would refresh the holder but never actually render — the
/// face stayed Blinn-Phong. Recomposes only the faces whose material genuinely
/// changed (`refresh_face_material`
/// returns `false` for an unchanged echo), so a moving prim's per-update holder
/// refresh costs a lookup, not a recomposition.
///
/// A face that gained its material while still sharing a cached one is skipped
/// for the same reason as in [`register_pbr_materials`], which registers it
/// once the detach net has made it private.
pub fn register_changed_render_materials(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    changed: Query<(&ObjectRenderMaterials, &Children), Changed<ObjectRenderMaterials>>,
    faces: HolderFaces,
) {
    for (holder, children) in &changed {
        for child in children.iter() {
            let Ok((material, face, FaceTextureDebug(texture_face), forced)) = faces.get(child)
            else {
                continue;
            };
            let face_index = face.face_id.as_usize();
            let Some(&(face_id, material_id)) = holder
                .faces
                .iter()
                .find(|(index, _id)| usize::from(*index) == face_index)
            else {
                continue;
            };
            let key = (holder.scoped_id, face_id);
            let base_uv = materials
                .get(&material.0)
                .map_or(Affine2::IDENTITY, |standard| standard.base.uv_transform);
            if manager.refresh_face_material(
                key,
                AssetKey::from(material_id),
                &material.0,
                base_uv,
                FaceIdentity::new(child, texture_face.glow, forced),
            ) {
                recompose_face(&mut manager, &mut textures, &mut materials, key);
            }
        }
    }
}

/// The queries a linkset's PBR-face walk reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the geometry holders that
/// say which faces carry a render material, the hierarchy the walk descends,
/// and the faces themselves.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct LinksetFaces<'w, 's> {
    /// Each geometry holder's `face → material id` table.
    holders: Query<'w, 's, &'static ObjectRenderMaterials>,
    /// Parent links, to resolve a holder to the object carrying the scoped id.
    parents: Query<'w, 's, &'static ChildOf>,
    /// Scene identities, for that scoped id.
    scene: Query<'w, 's, &'static SceneObject>,
    /// Parent → children, the walk's edges.
    children: Query<'w, 's, &'static Children>,
    /// The faces: their Linden index, their `TextureEntry` value, their handle.
    faces: Query<
        'w,
        's,
        (
            &'static PrimFaceEntity,
            &'static FaceTextureDebug,
            &'static MeshMaterial3d<FaceMaterial>,
        ),
    >,
}

/// Revert a face to its Blinn-Phong appearance when its object's PBR render
/// material is cleared **in-world** (Phase 3): [`apply_render_materials`](crate::objects)
/// removes the [`ObjectRenderMaterials`] holder the moment an object update
/// carries no render material (the material deleted / unset with the build tool),
/// so a `RemovedComponents<ObjectRenderMaterials>` reader drops each of the
/// holder's faces' PBR slots and recomposes their diffuse / Blinn-Phong layer —
/// then re-registers each face's legacy `LLMaterial` (its `TextureEntry`
/// `material_id`, if any) so its specular / normal come back, since the PBR
/// material no longer supersedes it.
///
/// The removed component's data (its `scoped_id` / face list) is gone by the time
/// this reads, so the object's scoped id is resolved from the geometry holder's
/// parent [`SceneObject`] and each face's index from its [`PrimFaceEntity`]
/// (mirroring [`restore_stopped_animations`](crate::texture_anim::restore_stopped_animations),
/// which likewise reacts to a removed holder without its data).
///
/// A holder removed because its **object despawned** is skipped: the parent
/// [`SceneObject`] lookup fails once the entity is gone, and a re-added holder
/// (the component removed and re-inserted in one frame) is skipped because the
/// live query still finds it.
pub fn revert_removed_render_materials(
    mut removed: RemovedComponents<ObjectRenderMaterials>,
    mut manager: ResMut<MaterialManager>,
    mut legacy: ResMut<LegacyMaterialManager>,
    mut paint: FaceStoresParam,
    linkset: LinksetFaces,
) {
    for holder_entity in removed.read() {
        // A holder whose component was removed and re-added in the same frame (a
        // material swapped, not cleared) still has a live `ObjectRenderMaterials`;
        // `register_changed_render_materials` handles it, so skip the revert.
        if linkset.holders.get(holder_entity).is_ok() {
            continue;
        }
        // The geometry holder is a child of the object entity, which carries the
        // scoped id; the lookup fails (and the holder is skipped) once the object
        // has despawned.
        let Ok(child_of) = linkset.parents.get(holder_entity) else {
            continue;
        };
        let Ok(scene_object) = linkset.scene.get(child_of.parent()) else {
            continue;
        };
        let scoped = scene_object.scoped_id;
        let Ok(face_entities) = linkset.children.get(holder_entity) else {
            continue;
        };
        for &face_entity in face_entities {
            let Ok((face, FaceTextureDebug(texture_face), material)) =
                linkset.faces.get(face_entity)
            else {
                continue;
            };
            // A face index always fits in a `u8` (the `TextureEntry` face count), the
            // width `FaceKey` and the render-material holder index use.
            let Ok(face_index) = u8::try_from(face.face_id.get()) else {
                continue;
            };
            let key = (scoped, face_index);
            if !manager.revert_face_to_diffuse(key, &material.0, texture_face, &mut paint.stores())
            {
                continue;
            }
            // The legacy material was superseded (never applied) while the PBR
            // material rendered; re-register it now so its specular / normal return
            // (applied on-demand if already cached, else fetched).
            if let Some(material_id) = texture_face.material_id
                && !material_id.is_nil()
            {
                preview_legacy_material(
                    &mut legacy,
                    &mut paint.manager,
                    &mut paint.materials,
                    &material.0,
                    material_id,
                );
            }
        }
    }
}

/// Poll the in-flight material fetches; fold each result into the decoded cache
/// (or mark it unavailable), then recompose every registered face whose base
/// material just decoded — applying its base scalars, any override, and its
/// texture maps.
pub fn poll_materials(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
) {
    // Collect finished ids first — the borrow of the task map cannot overlap the
    // mutation of the decoded / unavailable maps.
    let mut finished: Vec<(AssetKey, Option<GltfMaterial>)> = Vec::new();
    for (&id, task) in &mut manager.inflight {
        if let Some(result) = block_on(poll_once(task)) {
            finished.push((id, result));
        }
    }
    let mut newly_decoded: Vec<AssetKey> = Vec::new();
    for (id, result) in finished {
        let _removed = manager.inflight.remove(&id);
        match result {
            Some(material) => {
                debug!("material {} decoded", id.uuid());
                let _prev = manager.decoded.insert(id, material);
                newly_decoded.push(id);
            }
            None => {
                let _inserted = manager.unavailable.insert(id);
            }
        }
    }

    // Recompose every face whose base material just became available.
    for id in newly_decoded {
        let keys: Vec<FaceKey> = manager
            .face_slots
            .iter()
            .filter(|(_key, slot)| slot.material_id == id)
            .map(|(key, _slot)| *key)
            .collect();
        for key in keys {
            recompose_face(&mut manager, &mut textures, &mut materials, key);
        }
    }
}

/// Write each queued transparency verdict onto its face entity: a face the glTF
/// gate culled is hidden and marked [`TransparencyCulled`], one it clears is shown
/// and unmarked.
///
/// The queue is filled wherever a verdict can change — a material composing
/// (`recompose_face`, reached from registration, decode, override and preview
/// alike) and a face handed back to its legacy tint verdict
/// (`revert_face_to_diffuse`, [`apply_blinn_phong_hide`]) — so this is the one
/// place a PBR face's visibility is written, and it costs nothing on a frame where
/// no face was composed.
///
/// Runs in `PostUpdate`, before Bevy propagates visibility: that is after every
/// filler *and* after the object build, which re-describes a rebuilt face entity
/// with the legacy verdict (`objects::spawn_face_entity` cannot know a material is
/// coming), so the PBR answer lands over it in the same frame it was overwritten.
pub fn apply_pbr_face_visibility(
    mut manager: ResMut<MaterialManager>,
    mut commands: Commands,
    mut faces: Query<(&mut Visibility, Has<TransparencyCulled>)>,
) {
    for ((scoped, face_index), entity, visible) in core::mem::take(&mut manager.visibility) {
        let Ok((mut visibility, culled)) = faces.get_mut(entity) else {
            // The face despawned between the composition and this drain.
            continue;
        };
        // `set_if_neq`, not a plain write: `Visibility` is change-detected, and a
        // face whose verdict did not move must not mark it changed — a write per
        // composed face per frame would re-run every `Changed<Visibility>` reader
        // for nothing.
        let _changed = visibility.set_if_neq(if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        // `visible == culled` is the mark disagreeing with the verdict — shown but
        // marked culled, or hidden but unmarked. Only then is it touched:
        // inserting a component marks it changed and shifts the entity's
        // archetype, and a frame that recomposes a linkset's every face would
        // otherwise pay both for each of them.
        if visible == culled
            && let Ok(mut face) = commands.get_entity(entity)
        {
            if visible {
                face.try_remove::<TransparencyCulled>();
            } else {
                // Only the *transition* into the cull is logged, and only on this
                // target: a gate that quietly stops drawing something has to be
                // able to say what it stopped drawing, or a bug in it is
                // indistinguishable from a bug anywhere else in the pipeline.
                // Turn it on with
                // `RUST_LOG=info,sl_viewer::transparency_cull=debug`.
                debug!(
                    target: TRANSPARENCY_CULL_LOG_TARGET,
                    "glTF transparency cull hid {scoped} face {face_index}",
                );
                face.try_insert(TransparencyCulled);
            }
        }
    }
}

/// Apply per-face GLTF material overrides (P27.2) pushed by the simulator in a
/// GLTF material-override `GenericStreamingMessage`. Each affected face's override
/// document is decoded and stored (or cleared, when it reverts to base), and the
/// face recomposed so the delta layers onto its base material. Faces of the same
/// object omitted from the message have their override cleared, mirroring the
/// reference (`LLGLTFMaterialList::applyOverrideMessage`).
pub fn apply_material_overrides(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    mut events: MessageReader<SlEvent>,
) {
    for SlEvent(event) in events.read() {
        let SlSessionEvent::GltfMaterialOverride {
            local_id,
            faces,
            overrides,
            ..
        } = event
        else {
            continue;
        };
        let scoped = *local_id;
        debug!(
            "GLTF material override for object {scoped} on {} face(s)",
            faces.len()
        );
        let mut present: HashSet<u8> = HashSet::new();
        for (face, raw) in faces.iter().zip(overrides.iter()) {
            present.insert(*face);
            let key = (scoped, *face);
            let decoded = parse_material_override(raw).unwrap_or_else(|error| {
                warn!("unreadable GLTF material override for {scoped} face {face}: {error}");
                MaterialOverride::default()
            });
            if decoded.is_empty() {
                let _removed = manager.overrides.remove(&key);
            } else {
                let _prev = manager.overrides.insert(key, decoded);
            }
            recompose_face(&mut manager, &mut textures, &mut materials, key);
        }
        // Clear overrides on this object's faces the message no longer lists (a
        // revert to base for a face whose override was dropped).
        let stale: Vec<FaceKey> = manager
            .overrides
            .keys()
            .filter(|(object, face)| *object == scoped && !present.contains(face))
            .copied()
            .collect();
        for key in stale {
            let _removed = manager.overrides.remove(&key);
            recompose_face(&mut manager, &mut textures, &mut materials, key);
        }
    }
}

/// Recompose the faces the build tool edited locally
/// ([`MaterialManager::apply_local_override`]) so an override edit shows
/// immediately (the prim, once its base material has decoded), independent of the
/// simulator's echo.
pub fn drive_local_overrides(
    mut manager: ResMut<MaterialManager>,
    mut textures: ResMut<TextureManager>,
    mut materials: ResMut<Assets<FaceMaterial>>,
) {
    if manager.local_recompose.is_empty() {
        return;
    }
    let keys = core::mem::take(&mut manager.local_recompose);
    for key in keys {
        recompose_face(&mut manager, &mut textures, &mut materials, key);
    }
}

/// What decides whether the Blinn-Phong hide is on, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the build tool, the material
/// mode it is showing, and the selection whose linksets are previewed.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct HideGate<'w> {
    /// Whether the build tool is open.
    tool: Res<'w, EditToolState>,
    /// Which material mode its Texture tab shows.
    mode: Res<'w, MatModeState>,
    /// The selection whose whole linkset is previewed.
    selection: Res<'w, SelectionSet>,
    /// The object model, to resolve a selected part to its linkset root.
    objects: Res<'w, ObjectState>,
}

/// Hide or restore each PBR face's render material for the build tool's
/// Blinn-Phong editing mode — the Firestorm FIRE-35138 behaviour ("show the
/// selection in Blinn-Phong"): while the Build Tools floater is open **and** its
/// Texture tab is on the Material (Blinn-Phong) mode, every PBR face of a
/// **selected linkset** renders its Blinn-Phong layer instead of its PBR material,
/// so its diffuse / tint / surface flags can be judged as they are edited; leaving
/// build mode, switching to the PBR tab, or deselecting restores the PBR material.
///
/// This diverges from the reference in one deliberate way ([[sl-client-prefer-maximal-scope]]):
/// the reference hides only the selected **prims**, but we hide the whole
/// **linkset** so a multi-prim build (a house's walls + floor + roof) is judged as
/// a coherent whole rather than one wall in Blinn-Phong beside PBR everything else.
///
/// The face keeps its one stable [`StandardMaterial`] handle throughout (so every
/// other system that reads it is unaffected); only its composition is swapped
/// between the PBR material (`recompose_face`) and the Blinn-Phong material
/// ([`compose_face_material`]). While a face is in `hidden`
/// its PBR (re)composition is suppressed, so a material / override / map that
/// arrives mid-edit cannot overwrite the preview.
///
/// Only recomputed when its inputs change (the tool, the mode, the selection) or a
/// new face registered, so the linkset walk is not paid every frame.
pub fn apply_blinn_phong_hide(
    gate: HideGate,
    new_faces: Query<(), Changed<PrimFaceEntity>>,
    mut manager: ResMut<MaterialManager>,
    mut legacy: ResMut<LegacyMaterialManager>,
    mut paint: FaceStoresParam,
    linkset: LinksetFaces,
) {
    // Recompute only on a real change; a face already hidden stays hidden without
    // work (its PBR recomposition is suppressed, so nothing un-hides it silently).
    if !(gate.tool.is_changed()
        || gate.mode.is_changed()
        || gate.selection.is_changed()
        || !new_faces.is_empty())
    {
        return;
    }

    // The PBR faces that should render Blinn-Phong now: every PBR face of a
    // selected linkset, but only while the build tool is open on the Blinn-Phong
    // (Material) mode. Keyed like `face_slots`, carrying the face entity so its
    // `TextureEntry` is read when it is (re)composed as Blinn-Phong.
    let mut want: HashMap<FaceKey, Entity> = HashMap::new();
    if gate.tool.active && gate.mode.is_material() {
        for node in gate.selection.iter() {
            // Hide the **whole linkset**, not just the selected prim: a Select-Face
            // (or edit-linked) selection carries the clicked *part*, whose subtree
            // holds only its own faces — resolve to the linkset root so a sibling
            // prim of a multi-prim build is previewed in Blinn-Phong too (the whole
            // house, not one wall). Falls back to the node's own entity when the
            // root is not resolvable.
            let root_scoped = gate
                .objects
                .linkset_root_of(&node.scoped)
                .unwrap_or(node.scoped);
            let root_entity = gate
                .objects
                .entity_by_scoped(&root_scoped)
                .unwrap_or(node.entity);
            collect_linkset_pbr_faces(root_entity, &linkset, &mut want);
        }
    }
    let want_keys: HashSet<FaceKey> = want.keys().copied().collect();

    // Restore PBR on faces that left the set (deselected, mode switched, build
    // mode closed): drop any Blinn-Phong diffuse still parked on the handle so it
    // cannot land over the restored PBR composition, then recompose the material.
    let to_show: Vec<FaceKey> = manager.hidden.difference(&want_keys).copied().collect();
    for key in to_show {
        let _present = manager.hidden.remove(&key);
        if let Some(slot) = manager.face_slots.get(&key) {
            let handle = slot.handle.clone();
            paint.prim_textures.drop_pending_material(&handle);
            // Also drop anything the Blinn-Phong preview parked (the on-demand
            // material fetch and any legacy map still in flight), so nothing lands on
            // the extension of the now-restored PBR face.
            legacy.drop_pending_preview(&handle);
        }
        recompose_face(&mut manager, &mut paint.manager, &mut paint.materials, key);
    }

    // Hide PBR on faces that entered the set: drop any parked PBR map so a late one
    // cannot land over the Blinn-Phong preview, mark the face hidden (so its PBR
    // recomposition is suppressed from now on), then compose its Blinn-Phong look.
    for (key, entity) in want {
        if manager.hidden.contains(&key) {
            continue;
        }
        let Some(slot) = manager.face_slots.get(&key) else {
            continue;
        };
        let handle = slot.handle.clone();
        let forced = slot.forced.map(ForcedFaceTexture);
        for pbr_slot in PbrSlot::ALL {
            drop_texture_patches(&mut manager, &handle, pbr_slot);
        }
        let _absent = manager.hidden.insert(key);
        let Ok((_face, FaceTextureDebug(texture_face), _material)) = linkset.faces.get(entity)
        else {
            continue;
        };
        // Drawn with the texture `@setcam_textures` forces, if it does.
        let texture_face = drawn_face(texture_face, forced.as_ref());
        // The face renders its Blinn-Phong layer while it is hidden, so it is the
        // *legacy* transparency verdict that applies to it — the glTF one belongs
        // to a composition this face is not showing. Leaving the PBR answer
        // standing would hide a face the preview exists to let the user judge.
        // Leaving the set recomposes it, which queues the PBR verdict again.
        manager
            .visibility
            .push((key, entity, !is_fully_transparent(&texture_face)));
        compose_face_material(
            &handle,
            &texture_face,
            &mut paint.stores(),
            MATERIAL_TEXTURE_PRIORITY,
            TextureAlpha::Mask,
        );
        // Layer the face's real legacy specular / normal over the Blinn-Phong diffuse
        // just composed, so the FIRE-35138 preview shows the material as it renders
        // in-world. Fetched on-demand here (not eagerly for every PBR face): applied
        // now if already cached, else requested and applied when it arrives.
        if let Some(material_id) = texture_face.material_id
            && !material_id.is_nil()
        {
            preview_legacy_material(
                &mut legacy,
                &mut paint.manager,
                &mut paint.materials,
                &handle,
                material_id,
            );
        }
    }
}

/// Walk the linkset rooted at `root`, collecting every PBR face (a face whose
/// index appears in its geometry holder's [`ObjectRenderMaterials`]) into `out`,
/// keyed by its scoped-object + face index and carrying the face entity. The whole
/// subtree is descended (through nested linkset-child objects) so a multi-prim
/// build's every PBR face is included.
fn collect_linkset_pbr_faces(
    root: Entity,
    linkset: &LinksetFaces,
    out: &mut HashMap<FaceKey, Entity>,
) {
    let mut stack = vec![root];
    while let Some(entity) = stack.pop() {
        if let Ok(holder) = linkset.holders.get(entity)
            && let Ok(holder_children) = linkset.children.get(entity)
        {
            for child in holder_children.iter() {
                let Ok((face, _debug, _material)) = linkset.faces.get(child) else {
                    continue;
                };
                let face_index = face.face_id.as_usize();
                if let Some(&(face_id, _material_id)) = holder
                    .faces
                    .iter()
                    .find(|(index, _id)| usize::from(*index) == face_index)
                {
                    let _prev = out.insert((holder.scoped_id, face_id), child);
                }
            }
        }
        if let Ok(list) = linkset.children.get(entity) {
            for child in list.iter() {
                stack.push(child);
            }
        }
    }
}

/// Recompose one registered face's [`StandardMaterial`]: layer its override (if
/// any) onto its base material, write the effective scalars / UV placement, and
/// (re)request its texture maps.
///
/// A GLTF render material **supersedes** the face's Blinn-Phong layer (the
/// reference viewer's `getGLTFRenderMaterial`), so a PBR face never falls back to
/// its legacy diffuse/normal appearance: while the base asset is still fetching
/// (or turned out unavailable) the glTF **default** material stands in — neutral
/// white PBR, exactly as the reference renders a face whose `LLFetchedGLTFMaterial`
/// has not yet loaded — rather than leaving the Blinn-Phong texture showing
/// through. The face is recomposed again with the real scalars/maps once the
/// asset decodes.
fn recompose_face(
    manager: &mut MaterialManager,
    textures: &mut TextureManager,
    materials: &mut Assets<FaceMaterial>,
    key: FaceKey,
) {
    // A face whose PBR material is hidden for the Blinn-Phong build-tool preview
    // (FIRE-35138) renders its Blinn-Phong composition; suppress the PBR
    // (re)composition so a late material / override / map does not overwrite it.
    if manager.hidden.contains(&key) {
        return;
    }
    let Some(slot) = manager.face_slots.get(&key) else {
        return;
    };
    let material_id = slot.material_id;
    let handle = slot.handle.clone();
    let base_uv = slot.base_uv;
    let entity = slot.entity;
    let glow = slot.glow;
    let forced = slot.forced;
    let decoded = manager.decoded.get(&material_id).copied();
    debug!(
        "recomposing {} face {} on material {} ({})",
        key.0,
        key.1,
        material_id.uuid(),
        if decoded.is_some() {
            "decoded"
        } else {
            "not decoded yet"
        }
    );
    let base = decoded.unwrap_or_default();
    let mut effective = base;
    if let Some(over) = manager.overrides.get(&key) {
        over.apply_to(&mut effective);
    }
    // `@setcam_textures` takes the base-colour slot whatever the material and
    // its override name there, keeping the slot's own placement — the
    // reference rewrites only the texture id (`setAllObjectPBRDefaultTextures`).
    if let Some(forced) = forced {
        effective.base_color_texture =
            Some(forced_base_color(effective.base_color_texture, forced));
    }
    // The glTF half of the reference's transparency gate, decided from the
    // material this face actually renders — the base with its override folded on,
    // which is what an override that zeroes (or restores) the base-colour alpha
    // has to be judged by.
    manager.visibility.push((
        key,
        entity,
        !pbr_face_is_fully_transparent(&effective, glow),
    ));
    apply_material_scalars(materials, &handle, &effective, base_uv);
    request_material_textures(manager, textures, materials, &handle, &effective);
}

/// The base-colour texture slot with `forced` in place of whatever texture it
/// names, keeping its `KHR_texture_transform` (the identity when the material
/// named no base-colour texture).
fn forced_base_color(slot: Option<GltfTexture>, forced: TextureKey) -> GltfTexture {
    GltfTexture {
        id: forced,
        transform: slot.map(|texture| texture.transform).unwrap_or_default(),
    }
}

/// Whether a face carrying this **composed** glTF render material is fully
/// transparent, and so must not be drawn at all — the glTF half of the reference's
/// transparency gate (`LLVOVolume::rebuildGeom`, `llvovolume.cpp`), the twin of
/// `objects::is_fully_transparent` on a legacy face's tint.
///
/// The reference states it twice, once per pool a PBR face can land in. A blending
/// PBR face goes to the alpha pool (`LLPipeline::getPoolTypeFromTE` returns
/// `POOL_ALPHA` for *any* `ALPHA_MODE_BLEND` material), where the gate reads its
/// alpha from the material rather than from the texture entry:
///
/// ```text
/// F32 alpha;
/// if (is_pbr) { alpha = gltf_mat ? gltf_mat->mBaseColor.mV[3] : 1.0f; }
/// else        { alpha = te->getColor().mV[3]; }
/// if (alpha > 0.f || te->getGlow() > 0.f) { add_face(sAlphaFaces, ...); }
/// ```
///
/// and the same verdict again where a PBR face reaches the opaque pools —
/// unreachable in theory, which is what the reference's own comment says, but kept
/// because a rigged face was seen to get there:
///
/// ```text
/// bool should_render = true;
/// if (gltf_mat->mAlphaMode == LLGLTFMaterial::ALPHA_MODE_BLEND)
/// {
///     if (gltf_mat->mBaseColor.mV[3] == 0.0f && !LLDrawPoolAlpha::sShowDebugAlpha)
///     { should_render = false; }
/// }
/// ```
///
/// Both cull the same face — a `BLEND` material at base-colour alpha exactly zero
/// — and the alpha-pool one keeps it when the *texture entry* glows, so the glow
/// term stays a legacy fact here. The alpha-mode test is what keeps the gate off
/// an `OPAQUE` or `MASK` material whose base-colour factor happens to carry a zero
/// alpha: such a material renders opaque, and its alpha is never read.
///
/// The two halves are **alternatives, not a conjunction**: a PBR face's tint is
/// not what decides it, so a face whose texture entry is transparent but whose
/// glTF base colour is opaque draws (and the legacy build-time verdict, which had
/// no way to know a material was coming, is overwritten rather than and-ed).
#[must_use]
pub fn pbr_face_is_fully_transparent(material: &GltfMaterial, glow: f32) -> bool {
    let Some(&alpha) = material.base_color.get(3) else {
        return false;
    };
    matches!(material.alpha_mode, GltfAlphaMode::Blend) && alpha <= 0.0 && glow <= 0.0
}

/// Write a decoded [`GltfMaterial`]'s scalar / factor fields onto a face's base
/// [`StandardMaterial`] (base colour linear factor, metallic / roughness,
/// emissive, alpha mode + cutoff, double-sided / cull-mode, and the base-colour UV
/// transform), and the **per-map UV transforms** onto the face's [`SlFaceExt`]
/// extension. The base carries only the base-colour texture; the normal /
/// metallic-roughness / emissive maps are filled into the extension later by
/// [`apply_pbr_textures`] and sampled at their own transform.
fn apply_material_scalars(
    materials: &mut Assets<FaceMaterial>,
    handle: &Handle<FaceMaterial>,
    material: &GltfMaterial,
    base_uv: Affine2,
) {
    let Some(mut material_asset) = materials.get_mut(handle) else {
        return;
    };
    {
        let standard = &mut material_asset.base;
        let [r, g, b, a] = material.base_color;
        standard.base_color = Color::linear_rgba(r, g, b, a);
        standard.metallic = material.metallic_factor;
        standard.perceptual_roughness = material.roughness_factor;
        let [er, eg, eb] = material.emissive_factor;
        standard.emissive = LinearRgba::rgb(er, eg, eb);
        standard.double_sided = material.double_sided;
        standard.cull_mode = if material.double_sided {
            None
        } else {
            Some(Face::Back)
        };
        standard.alpha_mode = match material.alpha_mode {
            GltfAlphaMode::Opaque => AlphaMode::Opaque,
            GltfAlphaMode::Mask => AlphaMode::Mask(material.alpha_cutoff),
            GltfAlphaMode::Blend => AlphaMode::Blend,
        };
        // The base-colour texture stays in the base material, at the face's diffuse
        // (texture-entry) placement composed with its own `KHR_texture_transform`.
        // Recomposing from the captured `base_uv` (not the live `uv_transform`)
        // keeps a re-application (a later override) from stacking the transform.
        // `Mul::mul` (a method, not `*`) keeps clear of the workspace
        // `arithmetic_side_effects` lint the glam operators trip.
        standard.uv_transform = compose_map_uv(base_uv, material.base_color_texture);
    }
    // The other three maps live in the extension so each samples at its own per-map
    // transform (composed onto the same `base_uv`); the shader re-samples them when
    // their `map_flags` bit is set by `apply_pbr_textures`.
    {
        let params = &mut material_asset.extension.params;
        params.mode = SL_FACE_MODE_PBR;
        params.set_pbr_transforms(
            compose_map_uv(base_uv, material.normal_texture),
            compose_map_uv(base_uv, material.metallic_roughness_texture),
            compose_map_uv(base_uv, material.emissive_texture),
        );
        // Clear any legacy specular state a prior Blinn-Phong composition of this
        // handle left (the FIRE-35138 hide, reverted): the PBR mode already disables
        // the specular lobe, but drop the re-sample bit so the shader does not sample
        // a now-superseded map, and zero the scalars for tidiness.
        params.map_flags &= !MAP_FLAG_SPEC;
        params.glossiness = 0.0;
        params.env_intensity = 0.0;
    }
    material_asset.extension.specular_map = Handle::default();
}

/// Compose a face's diffuse placement `base_uv` with a PBR map's own
/// `KHR_texture_transform`, or just `base_uv` when the slot names no texture.
fn compose_map_uv(base_uv: Affine2, texture: Option<GltfTexture>) -> Affine2 {
    texture.map_or(base_uv, |texture| {
        base_uv.mul(gltf_uv_transform(&texture.transform))
    })
}

/// Reconcile a face's PBR texture slots to `effective` (the base material with any
/// override applied): request each slot the effective material names, and clear
/// any slot it does **not** name.
///
/// A GLTF render material supersedes the face's Blinn-Phong layer entirely (the
/// reference viewer's `getGLTFRenderMaterial`), so a slot the material does not
/// define is *cleared* rather than left showing the face's legacy diffuse/normal
/// texture: a factor-only material renders its base-colour factor, not the
/// leftover Blinn-Phong texture that was on the shared material before the PBR
/// composition. (A PBR face that is being shown as Blinn-Phong for editing — the
/// FIRE-35138 hide — has its PBR recomposition suppressed entirely, so this path
/// never runs for it; its handle is composed as Blinn-Phong instead.)
fn request_material_textures(
    manager: &mut MaterialManager,
    textures: &mut TextureManager,
    materials: &mut Assets<FaceMaterial>,
    handle: &Handle<FaceMaterial>,
    effective: &GltfMaterial,
) {
    for slot in PbrSlot::ALL {
        match slot.fetchable_texture(effective) {
            Some(id) => {
                textures.request_boosted(id, MATERIAL_TEXTURE_PRIORITY);
                manager
                    .texture_pending
                    .entry(id)
                    .or_default()
                    .push(PbrTexturePatch {
                        material: handle.clone(),
                        slot,
                    });
            }
            // The effective material does not name a (fetchable) texture for this
            // slot: clear it so the PBR factor stands alone, dropping any parked
            // patch first so a stale one cannot later re-fill the cleared slot.
            None => {
                drop_texture_patches(manager, handle, slot);
                if let Some(mut standard) = materials.get_mut(handle) {
                    slot.clear(&mut standard);
                }
            }
        }
    }
}

/// Drop any parked (not-yet-applied) texture patches targeting `handle`'s `slot`,
/// so an override that clears a slot is not later re-filled by a stale patch left
/// from an earlier composition of the same face.
fn drop_texture_patches(
    manager: &mut MaterialManager,
    handle: &Handle<FaceMaterial>,
    slot: PbrSlot,
) {
    for patches in manager.texture_pending.values_mut() {
        patches.retain(|patch| !(patch.material == *handle && patch.slot == slot));
    }
}

/// Fill each decoded PBR material texture into the face-material slots parked on
/// it: upload the map in its slot's colour space and drop it into the matching
/// [`StandardMaterial`] slot. Drains parked patches for any texture that has
/// decoded (whether freshly or already cached); the decode message only says
/// which textures failed, whose patches are dropped
/// ([`release_failed_textures`]).
pub fn apply_pbr_textures(
    mut manager: ResMut<MaterialManager>,
    store: Res<DecodedTextures>,
    mut decoded_messages: MessageReader<TextureDecoded>,
    mut budget: ResMut<TextureApplyBudget>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FaceMaterial>>,
) {
    let _released =
        release_failed_textures(&mut decoded_messages, &store, &mut manager.texture_pending);
    let ready: Vec<TextureKey> = manager
        .texture_pending
        .keys()
        .filter(|id| store.get(**id).is_some())
        .copied()
        .collect();
    for id in ready {
        let Some(decoded) = store.get(id).map(Arc::clone) else {
            continue;
        };
        let patches = manager.texture_pending.remove(&id).unwrap_or_default();
        // Overflow past this frame's shared image budget re-parks for a later frame,
        // so a cache-warm burst of PBR maps does not upload every slot at once (the
        // serial `extract_render_asset<GpuImage>` spike).
        let mut deferred: Vec<PbrTexturePatch> = Vec::new();
        for patch in patches {
            let srgb = patch.slot.is_srgb();
            // A slot image already uploaded for this (id, srgb) is free to reuse; only
            // a first-use build spends image budget. When the budget is spent, defer
            // the uncached patches — the cached ones still apply for free.
            let cached = manager.images.contains_key(&(id, srgb));
            if !cached && !budget.take_image() {
                deferred.push(patch);
                continue;
            }
            let image = manager.slot_image(&mut images, id, srgb, &decoded);
            let Some(mut material_asset) = materials.get_mut(&patch.material) else {
                continue;
            };
            // The base-colour texture stays on the base material (sampled at the
            // base UV transform); the other maps go into the extension so the shader
            // samples each at its own per-map transform. Setting a map's `map_flags`
            // bit is what turns that re-sampling on. Second Life packs occlusion into
            // the metallic-roughness red channel (ORM), which the shader reads.
            match patch.slot {
                PbrSlot::BaseColor => material_asset.base.base_color_texture = Some(image),
                PbrSlot::MetallicRoughness => {
                    material_asset.extension.metallic_roughness_map = image;
                    material_asset.extension.params.map_flags |= MAP_FLAG_MR;
                }
                PbrSlot::Normal => {
                    material_asset.extension.normal_map = image;
                    material_asset.extension.params.map_flags |= MAP_FLAG_NORMAL;
                }
                PbrSlot::Emissive => {
                    material_asset.extension.emissive_map = image;
                    material_asset.extension.params.map_flags |= MAP_FLAG_EMISSIVE;
                }
            }
        }
        if !deferred.is_empty() {
            manager
                .texture_pending
                .entry(id)
                .or_default()
                .extend(deferred);
        }
    }
}

/// Rebuild each uploaded PBR map whose texture has since decoded at another
/// resolution, and re-prepare the materials sampling it.
///
/// A map is uploaded from whatever decode the store holds when its first face
/// wants it — for a texture an ordinary face is also showing, that can be the
/// coarse level the face's first fetch asked for, before the map's own full-
/// resolution request lands, and nothing else would ever upload it again.
pub fn refresh_pbr_textures(
    mut manager: ResMut<MaterialManager>,
    store: Res<DecodedTextures>,
    mut budget: ResMut<TextureApplyBudget>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FaceMaterial>>,
) {
    refresh_derived_images(
        &mut manager.images,
        |(id, _srgb)| id,
        |(_id, srgb), decoded| upload_decoded(decoded, pbr_map_upload(srgb)),
        &store,
        &mut budget,
        &mut images,
        &mut materials,
    );
}

/// Convert a GLTF `KHR_texture_transform` into a Bevy UV [`Affine2`]. The
/// identity transform (no extension) maps to the identity affine, so composing it
/// is a no-op.
fn gltf_uv_transform(transform: &GltfTextureTransform) -> Affine2 {
    Affine2::from_scale_angle_translation(
        Vec2::new(transform.scale[0], transform.scale[1]),
        transform.rotation,
        Vec2::new(transform.offset[0], transform.offset[1]),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A [`GltfTexture`] naming `id` with the identity `KHR_texture_transform`.
    fn texture(id: TextureKey) -> GltfTexture {
        GltfTexture {
            id,
            transform: GltfTextureTransform::default(),
        }
    }

    #[test]
    fn factor_only_material_clears_every_slot() {
        // A PBR material with only factors (no texture maps) names no fetchable
        // texture in any slot, so every slot is *cleared* rather than left showing
        // the face's leftover Blinn-Phong diffuse — PBR fully supersedes the
        // legacy layer (the bug the fix addresses: a factor-only material used to
        // keep the diffuse texture bleeding through).
        let material = GltfMaterial::default();
        for slot in PbrSlot::ALL {
            assert_eq!(
                slot.fetchable_texture(&material),
                None,
                "{slot:?} of a factor-only material must clear, not keep the diffuse",
            );
        }
    }

    #[test]
    fn only_the_defined_slot_is_requested() {
        // A material that names only a base-colour texture requests exactly that
        // slot; the others clear (so their PBR factors stand, no Blinn-Phong
        // bleed-through).
        let id = TextureKey::from(Uuid::from_u128(0x1234));
        let material = GltfMaterial {
            base_color_texture: Some(texture(id)),
            ..GltfMaterial::default()
        };
        assert_eq!(PbrSlot::BaseColor.fetchable_texture(&material), Some(id));
        assert_eq!(
            PbrSlot::MetallicRoughness.fetchable_texture(&material),
            None
        );
        assert_eq!(PbrSlot::Normal.fetchable_texture(&material), None);
        assert_eq!(PbrSlot::Emissive.fetchable_texture(&material), None);
    }

    /// The glTF half of the transparency gate, clause by clause: only a
    /// **blending** material at base-colour alpha exactly zero culls the face, and
    /// only when the face's texture entry does not glow.
    ///
    /// The alpha-mode clause is the one that keeps the gate off a material whose
    /// base-colour factor happens to carry a zero alpha it never renders with; the
    /// glow clause is the reference's alpha-pool `alpha > 0.f || te->getGlow() >
    /// 0.f`, whose second term stays a texture-entry fact for a PBR face.
    #[test]
    fn only_a_blend_material_at_zero_base_alpha_culls_a_face() {
        let material = |alpha_mode: GltfAlphaMode, alpha: f32| GltfMaterial {
            alpha_mode,
            base_color: [1.0, 1.0, 1.0, alpha],
            ..GltfMaterial::default()
        };
        assert!(pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Blend, 0.0),
            0.0
        ));
        assert!(!pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Blend, 0.004),
            0.0
        ));
        assert!(!pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Blend, 1.0),
            0.0
        ));
        assert!(!pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Opaque, 0.0),
            0.0
        ));
        assert!(!pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Mask, 0.0),
            0.0
        ));
        assert!(!pbr_face_is_fully_transparent(
            &material(GltfAlphaMode::Blend, 0.0),
            0.25
        ));
    }

    /// The two halves of the gate are **alternatives**, not a conjunction: a PBR
    /// face's verdict comes from its composed glTF material and its texture-entry
    /// tint says nothing about it, so composing one overwrites whichever answer
    /// the build-time legacy verdict had written.
    ///
    /// Both directions, on the same drain: an opaque-tinted face whose material
    /// blends at zero alpha is hidden (the shadow-casting half of the bug — the
    /// legacy fix left this face drawn), and a zero-tinted face carrying an opaque
    /// material is shown again (the reference renders it; hiding it would be this
    /// gate applied where the reference does not apply it).
    #[test]
    fn a_pbr_face_takes_its_verdict_from_its_material_not_its_tint()
    -> Result<(), Box<dyn core::error::Error>> {
        use bevy::ecs::system::RunSystemOnce as _;

        let mut world = World::new();
        world.init_resource::<Assets<FaceMaterial>>();
        world.init_resource::<TextureManager>();
        world.init_resource::<MaterialManager>();

        // Two faces, each built with the legacy verdict its tint implies.
        let blending = world.spawn(Visibility::Inherited).id();
        let tinted_out = world.spawn((Visibility::Hidden, TransparencyCulled)).id();

        let scoped = ScopedObjectId::new(
            sl_client_bevy::CircuitId::new(1),
            sl_client_bevy::RegionLocalObjectId(42),
        );
        let cases = [
            (
                blending,
                0_u8,
                AssetKey::from(Uuid::from_u128(0xB1)),
                GltfMaterial {
                    alpha_mode: GltfAlphaMode::Blend,
                    base_color: [1.0, 1.0, 1.0, 0.0],
                    ..GltfMaterial::default()
                },
            ),
            (
                tinted_out,
                1_u8,
                AssetKey::from(Uuid::from_u128(0xB2)),
                GltfMaterial::default(),
            ),
        ];
        // Register each face against an already-decoded material and compose it,
        // exactly as `register_pbr_materials` does for a freshly-built face.
        world
            .run_system_once(
                move |mut manager: ResMut<MaterialManager>,
                      mut textures: ResMut<TextureManager>,
                      mut materials: ResMut<Assets<FaceMaterial>>| {
                    for (entity, face, id, material) in cases {
                        let _prev = manager.decoded.insert(id, material);
                        manager.register(
                            (scoped, face),
                            id,
                            Handle::default(),
                            Affine2::IDENTITY,
                            FaceIdentity::new(entity, 0.0, None),
                        );
                        recompose_face(&mut manager, &mut textures, &mut materials, (scoped, face));
                    }
                },
            )
            .map_err(|error| -> Box<dyn core::error::Error> {
                format!("composing the faces: {error}").into()
            })?;
        world.run_system_once(apply_pbr_face_visibility).map_err(
            |error| -> Box<dyn core::error::Error> { format!("draining: {error}").into() },
        )?;

        assert_eq!(
            world.entity(blending).get::<Visibility>().copied(),
            Some(Visibility::Hidden),
            "a blending material at zero base alpha culls the face whatever its tint",
        );
        assert!(
            world.entity(blending).contains::<TransparencyCulled>(),
            "and marks it, so the build tool can still click the prim it hid",
        );
        assert_eq!(
            world.entity(tinted_out).get::<Visibility>().copied(),
            Some(Visibility::Inherited),
            "an opaque material draws the face its transparent tint had hidden",
        );
        assert!(
            !world.entity(tinted_out).contains::<TransparencyCulled>(),
            "and clears the mark with it",
        );
        Ok(())
    }

    #[test]
    fn non_fetchable_slot_ids_clear() {
        // The nil id and the GLTF override-null sentinel are "no texture" — a slot
        // an override cleared reverts to its factor, it does not try to fetch the
        // sentinel or keep a stale map.
        for cleared in [Uuid::nil(), GLTF_OVERRIDE_NULL_UUID] {
            let material = GltfMaterial {
                normal_texture: Some(texture(TextureKey::from(cleared))),
                emissive_texture: Some(texture(TextureKey::from(cleared))),
                ..GltfMaterial::default()
            };
            assert_eq!(PbrSlot::Normal.fetchable_texture(&material), None);
            assert_eq!(PbrSlot::Emissive.fetchable_texture(&material), None);
        }
    }
}
