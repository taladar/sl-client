//! On-screen render priority (P20.2): rank every queued texture and mesh fetch
//! by how large the thing appears on screen, so what the camera looks at loads
//! first.
//!
//! Everything is fetched through the LOD-aware texture / mesh store admission
//! gates, which order queued work by an opaque
//! [`Priority`]. This module computes that priority
//! from on-screen importance and feeds it back to the two managers each
//! throttled frame:
//!
//! - the pixel area an object covers is [`ScreenMetrics::pixel_area`] — the
//!   reference viewer's `LLPipeline::calcPixelArea`, driven by the object's world
//!   bounding radius, its distance from the camera, and the camera's vertical
//!   field of view;
//! - that area maps to a scheduling priority through [`Priority::from_pixel_area`]
//!   (the reference viewer's texture decode priority *is* the max on-screen
//!   virtual size, `LLViewerFetchedTexture::calcDecodePriority`);
//! - [`drive_render_priority`] recomputes it for every visible face and mesh a
//!   few times a second and calls `TextureManager::set_priority` /
//!   `MeshManager::set_priority`, which re-rank the still-queued requests
//!   in place (a texture the camera turns toward rises, one it turns away sinks);
//! - the same pass also drives texture level-of-detail (P21.1): it calls
//!   `TextureManager::set_lod_for_area` with each face texture's on-screen
//!   pixel area, so a small / distant face is fetched (and kept) at a coarser
//!   discard level and upgraded as the camera approaches;
//! - mesh level-of-detail (P21.2): it computes each mesh object's
//!   [`MeshLod`] from its shape-weighted scale ([`LodScaleBias`]) and camera
//!   distance
//!   ([`MeshLod::for_distance`], the reference viewer's `LLVOVolume::calcLOD`)
//!   and calls `MeshManager::set_lod_for_area`, so a small / distant mesh is
//!   fetched (and kept) at a coarser geometry block and upgraded as the camera
//!   approaches;
//! - and prim level-of-detail (P21.3): it computes each client-tessellated
//!   object's [`PrimLod`] the same way ([`PrimLod::for_distance`], the same
//!   `LLVolumeLODGroup` tier selection) and records it in [`PrimLodTargets`], so
//!   `apply_prim_lod` re-tessellates a small / distant one at a coarser detail and
//!   refines it as the camera approaches. Both plain prims and **sculpts** are
//!   client-tessellated, and both are ranked here — a sculpt's grid is sized from
//!   its level exactly as the reference sizes it from the volume's detail.
//!
//! Assets the pixel-area pass does not cover — terrain detail textures and avatar
//! textures / bakes — are requested at a fixed boost (`AVATAR_BOOST_PRIORITY`)
//! instead (mirroring `LLGLTexture::BOOST_TERRAIN` / `BOOST_AVATAR`), so they are
//! not starved behind nearer prims. The own avatar / attachments / HUD would map
//! to the same full-resolution boost; those consumers arrive with later phases.

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::collections::{HashMap, HashSet};

use sl_client_bevy::{
    DEFAULT_LOD_FACTOR, LodScaleBias, MeshKey, MeshLod, PrimLod, PrimShapeFloat, Priority,
    ScreenMetrics, TextureKey, TreeLod,
};

use crate::meshes::MeshManager;
use crate::objects::{
    FaceTextureDebug, ForcedFaceTexture, ObjectCategory, ObjectDebugInfo, PrimLodTargets,
    SceneObject, TreeLodTargets,
};
use crate::textures::TextureManager;
use sl_viewer_world_api::TreeTier;
use sl_viewer_world_api::{PIXEL_AREA_CAP, ViewerCamera, on_hud_layer};

/// How often (seconds) the render-priority pass re-ranks the queued fetches. The
/// reference viewer re-derives every texture's virtual size once per frame; a few
/// times a second is ample here (a request only moves in the queue while it waits
/// behind the gate) and keeps the per-frame cost off the render thread.
const REPRIORITIZE_INTERVAL_SECS: f32 = 0.25;

/// The persisted-settings section the LOD-factor setting lives under.
const RENDER_SECTION: &[&str] = &["render"];

// The LOD factor is surfaced by three sliders above this crate (the
// preferences graphics tab, the quick-preferences panel, the photographer's
// window), so its key and their shared bounds live in `sl-viewer-settings`.
// [`SETTING_LOD_FACTOR`] is read by [`drive_render_priority`] each pass, so a
// change re-ranks on-screen geometry within `REPRIORITIZE_INTERVAL_SECS`.
pub use sl_viewer_settings::keys::render_priority::{
    LOD_FACTOR_MAX, LOD_FACTOR_MIN, SETTING_LOD_FACTOR,
};

/// Declare the persisted LOD-factor setting (default: the stock
/// [`DEFAULT_LOD_FACTOR`], i.e. the behaviour before the setting existed).
pub fn register_settings(settings: &mut sl_viewer_settings::ViewerSettings) {
    settings.register_in(
        RENDER_SECTION,
        SETTING_LOD_FACTOR,
        sl_settings::SettingValue::F32(DEFAULT_LOD_FACTOR),
        "setting-desc-RenderVolumeLODFactor",
    );
}

/// Whether `priority` sits in the boost band strictly above the pixel-area range
/// (terrain / avatar / worn-attachment textures). A boosted texture is fetched
/// at full resolution and excluded from pixel-area LOD management (P21.1): its
/// skinned / joint-parented entity transform does not reflect its on-screen
/// size, so the face pass cannot rank it, and it is deliberately loaded at full
/// fidelity regardless of apparent size (the reference viewer's `BOOST_*`
/// textures likewise skip discard reduction).
pub(crate) const fn is_boost_priority(priority: Priority) -> bool {
    priority.get() > PIXEL_AREA_CAP
}

/// The fixed boost priority for a **HUD** attachment's textures and mesh geometry
/// (`LLGLTexture::BOOST_HUD`, which likewise outranks the avatar and terrain
/// boosts): a HUD hangs off the screen rather than the world, always in front of
/// the eye and at full size, so the reference viewer treats every HUD face as
/// covering the whole screen (`LLVOVolume::updateTextureVirtualSize`) and pins it
/// to the finest level of detail (`calcLOD`). The world's pixel-area pass cannot
/// rank it at all — its entity sits in the HUD's own screen space, where the
/// camera distance is meaningless — so this boost, plus the full-screen area the
/// pass hands it instead, is what keeps a HUD sharp (P35.1).
pub(crate) const HUD_BOOST_PRIORITY: Priority = Priority::new(PIXEL_AREA_CAP + 4);

/// What the pixel-area pass ranks, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the view it projects into
/// and the two kinds of thing it projects.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct RankedScene<'w, 's> {
    /// The world camera's pose and projection.
    ///
    /// Qualified by `ViewerCamera`: the reflection probes (P33.2) spawn a
    /// `Camera3d` per probe-capture face, so a bare `With<Camera3d>` matches
    /// several and `single()` fails — which silently switched this whole
    /// re-prioritisation off.
    camera: Query<'w, 's, (&'static GlobalTransform, &'static Projection), With<ViewerCamera>>,
    /// The window, for the viewport height the pixel area is measured in.
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    /// Every face, ranked for its diffuse texture's fetch priority — the one
    /// it is drawn with, which `@setcam_textures` can make another than its
    /// own.
    faces: Query<
        'w,
        's,
        (
            &'static GlobalTransform,
            &'static FaceTextureDebug,
            Option<&'static ForcedFaceTexture>,
            Option<&'static RenderLayers>,
        ),
    >,
    /// Every object, ranked for its mesh / tessellation level of detail.
    objects: Query<
        'w,
        's,
        (
            &'static GlobalTransform,
            &'static ObjectDebugInfo,
            &'static SceneObject,
            Option<&'static RenderLayers>,
        ),
    >,
}

/// What the pixel-area pass writes its verdicts into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct RankTargets<'w> {
    /// The texture fetch priorities.
    textures: ResMut<'w, TextureManager>,
    /// The mesh level-of-detail requests.
    meshes: ResMut<'w, MeshManager>,
    /// The prim re-tessellation levels `apply_prim_lod` drains.
    prim_targets: ResMut<'w, PrimLodTargets>,
    /// The tree tiers `apply_tree_lod` drains.
    tree_targets: ResMut<'w, TreeLodTargets>,
}

/// Re-rank every queued texture and mesh fetch by on-screen pixel area (P20.2),
/// throttled to `REPRIORITIZE_INTERVAL_SECS`.
///
/// For each visible prim / sculpt / mesh face it computes the pixel area its
/// object covers (from the object's world bounding radius and camera distance)
/// and keeps the maximum area seen for each texture — the reference viewer's
/// `mMaxVirtualSize`, the largest any face using the texture reached this frame —
/// then feeds that through [`Priority::from_pixel_area`] to the texture manager.
/// Mesh geometry is ranked the same way from its owning object's pixel area.
///
/// Boosted assets (terrain, avatar) are requested at a fixed priority and are not
/// in these queries, so this pass leaves them at their boost.
///
/// A **HUD** attachment (P35.1) *is* in these queries — it is an ordinary object
/// entity, merely routed onto the HUD layer — but it is not in the world, so its
/// distance from the world camera says nothing about how large it appears. It is
/// therefore given the reference viewer's HUD treatment instead of a computed
/// area: every HUD face counts as covering the whole screen, its textures and
/// mesh take `HUD_BOOST_PRIORITY`, and its geometry is pinned to the finest
/// level of detail.
pub fn drive_render_priority(
    time: Res<Time>,
    mut since_last: Local<f32>,
    scene: RankedScene,
    mut targets: RankTargets,
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
) {
    *since_last += time.delta_secs();
    if *since_last < REPRIORITIZE_INTERVAL_SECS {
        return;
    }
    *since_last = 0.0;

    // The user's LOD factor ([`SETTING_LOD_FACTOR`]); the whole target set is
    // re-derived below, so a changed factor re-ranks everything this pass.
    let lod_factor = settings
        .as_ref()
        .and_then(|settings| settings.store().get_f32(SETTING_LOD_FACTOR).ok())
        .map_or(DEFAULT_LOD_FACTOR, |factor| {
            factor.clamp(LOD_FACTOR_MIN, LOD_FACTOR_MAX)
        });

    let Ok((camera_transform, Projection::Perspective(perspective))) = scene.camera.single() else {
        return;
    };
    let Ok(window) = scene.windows.single() else {
        return;
    };
    let metrics = ScreenMetrics::new(window.height(), perspective.fov);
    let camera_position = camera_transform.translation();
    // The area the reference viewer credits a HUD face with: the whole screen
    // (`LLViewerCamera::getScreenPixelArea`).
    let hud_area = window.width() * window.height();

    // The largest pixel area any face reached for each texture — the reference
    // viewer's per-texture `mMaxVirtualSize`.
    let mut texture_area: HashMap<TextureKey, f32> = HashMap::new();
    // The textures and meshes of HUD attachments, boosted below rather than ranked
    // by an on-screen area the HUD's own space cannot supply (P35.1).
    let mut hud_textures: HashSet<TextureKey> = HashSet::new();
    let mut hud_meshes: HashSet<MeshKey> = HashSet::new();
    for (transform, FaceTextureDebug(face), forced, layers) in &scene.faces {
        let texture_id = forced.map_or(face.texture_id, |ForcedFaceTexture(forced)| *forced);
        let area = if on_hud_layer(layers) {
            hud_textures.insert(texture_id);
            hud_area
        } else {
            face_pixel_area(&metrics, transform, camera_position)
        };
        let slot = texture_area.entry(texture_id).or_insert(0.0);
        *slot = slot.max(area);
    }

    // A mesh object's geometry is still fetching before its face entities exist,
    // so it is ranked from the object's own debug identity (its asset id + Second
    // Life scale) rather than a face. A mesh asset shared by several object
    // instances at different apparent sizes is aggregated the same way a texture
    // is: the largest pixel area (for priority) and the *finest* level any on-
    // screen instance warrants (for LOD) — so a shared mesh is not thrashed
    // between levels by whichever instance was visited last, and renders at the
    // fidelity its closest / largest use needs (P21.2). A sculpt's map is a
    // texture keyed by the same asset id, so its area is folded into the texture
    // aggregation; the store not fetching that id ignores it.
    let mut mesh_area: HashMap<MeshKey, f32> = HashMap::new();
    let mut mesh_lod: HashMap<MeshKey, MeshLod> = HashMap::new();
    // Fresh prim / tree LOD targets for this pass (P21.3 / P26.2); `apply_prim_lod`
    // / `apply_tree_lod` drain them.
    targets.prim_targets.0.clear();
    targets.tree_targets.0.clear();
    for (transform, info, scene, layers) in &scene.objects {
        // A HUD attachment is not in the world: its entity sits in the HUD's own
        // screen space, so the camera distance below would rank it by nonsense.
        // The reference viewer pins it to the finest detail and treats it as
        // full-screen instead (P35.1).
        let hud = on_hud_layer(layers);
        // The object's full scale-vector length: its half is the bounding-sphere
        // radius for pixel area. `LLVOVolume::calcLOD` ranks a volume's LOD by
        // the scale weighted per axis by its shape instead (`lod_radius`).
        let scale_length = Vec3::from_array(info.scale()).length();
        let lod_radius = lod_radius(scene.category, info);
        let distance = camera_position.distance(transform.translation());
        let Some(asset) = info.render_asset() else {
            // A plain prim (no mesh / sculpt asset) is client-tessellation LOD
            // managed (P21.3): pick the tier its on-screen size warrants and hand
            // it to `apply_prim_lod`, which re-tessellates the prim on a change.
            // A sculpt is too, but it has an asset (its map), so it is ranked in
            // the branch below rather than here.
            // Each prim tessellates its own shape, so — unlike a shared mesh asset
            // — there is no cross-instance aggregation.
            if scene.category == ObjectCategory::Prim {
                let desired = if hud {
                    PrimLod::FINEST
                } else {
                    PrimLod::for_distance(lod_radius, distance, lod_factor)
                };
                targets.prim_targets.0.insert(scene.scoped_id, desired);
            } else if scene.category == ObjectCategory::Tree && !hud {
                // A tree is procedurally generated (like a prim, no asset): pick the
                // branching tier its on-screen size warrants, or the billboard
                // imposter once it is tiny on screen (P26.2). A tree cannot be worn,
                // so a HUD one is left at the tier it was built with.
                let area = metrics.pixel_area(0.5 * scale_length, distance);
                let desired = tree_tier_for_size(scale_length, distance, area, lod_factor);
                targets.tree_targets.0.insert(scene.scoped_id, desired);
            }
            continue;
        };
        let area = if hud {
            hud_area
        } else {
            metrics.pixel_area(0.5 * scale_length, distance)
        };
        // A sculpt's asset is its *map texture*, not mesh geometry: it is
        // client-tessellated like a plain prim, so it takes a `PrimLod` target
        // rather than the mesh-store LOD below (which its key would not match
        // anyway). Its map's pixel area still flows into the texture aggregation
        // at the end of the loop, as it did before.
        if scene.category == ObjectCategory::Sculpt {
            let desired = if hud {
                PrimLod::FINEST
            } else {
                PrimLod::for_distance(lod_radius, distance, lod_factor)
            };
            targets.prim_targets.0.insert(scene.scoped_id, desired);
        }
        let mesh_key = MeshKey::from(asset);
        if hud {
            hud_meshes.insert(mesh_key);
            hud_textures.insert(TextureKey::from(asset));
        }
        let area_slot = mesh_area.entry(mesh_key).or_insert(0.0);
        *area_slot = area_slot.max(area);
        let desired = if hud {
            MeshLod::FINEST
        } else {
            MeshLod::for_distance(lod_radius, distance, lod_factor)
        };
        let lod_slot = mesh_lod.entry(mesh_key).or_insert(MeshLod::COARSEST);
        *lod_slot = lod_slot.finer_of(desired);
        // Offer the same area to the texture store, aggregated by the maximum, for
        // a sculpt map (or a mesh-asset id also used as a texture).
        let texture_slot = texture_area.entry(TextureKey::from(asset)).or_insert(0.0);
        *texture_slot = texture_slot.max(area);
    }

    for (id, area) in texture_area {
        let priority = if hud_textures.contains(&id) {
            HUD_BOOST_PRIORITY
        } else {
            Priority::from_pixel_area(area)
        };
        targets.textures.set_priority(id, priority);
        // Pixel-area LOD (P21.1): pick the discard level the on-screen size of
        // the face warrants and upgrade / downgrade the store entry toward it.
        // A no-op for a boosted (full-resolution) or not-yet-decoded texture. A HUD
        // face's area is the whole screen, so a LOD-managed texture it shares with
        // world geometry is pulled to its finest level rather than discarded.
        targets.textures.set_lod_for_area(id, area);
    }
    for (mesh_key, area) in mesh_area {
        let priority = if hud_meshes.contains(&mesh_key) {
            HUD_BOOST_PRIORITY
        } else {
            Priority::from_pixel_area(area)
        };
        targets.meshes.set_priority(mesh_key, priority);
    }
    for (mesh_key, desired) in mesh_lod {
        // Mesh LOD (P21.2): upgrade / downgrade the managed mesh toward the finest
        // level any on-screen instance warrants. A no-op for a boosted (finest,
        // unmanaged) or not-yet-decoded mesh.
        targets.meshes.set_lod_for_area(mesh_key, desired);
    }
}

/// The radius `LLVOVolume::calcLOD` ranks a volume's level of detail by: its
/// scale weighted per axis by the volume's `mLODScaleBias`. A prim or sculpt
/// takes the bias of its shape, a mesh the default half of every axis. The
/// other categories never reach a volume LOD, and take the default.
fn lod_radius(category: ObjectCategory, info: &ObjectDebugInfo) -> f32 {
    let bias = match category {
        ObjectCategory::Prim | ObjectCategory::Sculpt => {
            PrimShapeFloat::from_params(&info.shape()).lod_scale_bias()
        }
        ObjectCategory::Mesh
        | ObjectCategory::Avatar
        | ObjectCategory::Tree
        | ObjectCategory::Grass
        | ObjectCategory::Other => LodScaleBias::DEFAULT,
    };
    bias.radius(info.scale())
}

/// Pixel area below which a tree drops to the [`TreeTier::Billboard`] imposter —
/// once it covers only a small patch of screen, the crossed-quad billboard stands
/// in for the branch geometry (P26.2). Roughly a 24×24-pixel footprint.
const TREE_BILLBOARD_MAX_PIXEL_AREA: f32 = 576.0;

/// Select a tree's `TreeTier` from its on-screen size (P26.2): the crossed-quad
/// [`TreeTier::Billboard`] imposter once its pixel `area` is tiny, else the
/// branching [`TreeLod`] its distance warrants (the reference viewer's
/// `LLVOTree::mTrunkLOD` selection, reusing the shared `LLVOVolume::calcLOD` tier).
fn tree_tier_for_size(scale_length: f32, distance: f32, area: f32, lod_factor: f32) -> TreeTier {
    if area < TREE_BILLBOARD_MAX_PIXEL_AREA {
        return TreeTier::Billboard;
    }
    // `MeshLod` indexes 0 (coarsest) ..= 3 (finest); `TreeLod` indexes 0 (finest,
    // `Highest`) ..= 3 (coarsest, `Low`), so the mesh tier maps by mirroring.
    let tier = MeshLod::for_distance(scale_length, distance, lod_factor);
    TreeTier::Lod(TreeLod::from_index(
        3usize.saturating_sub(usize::from(tier.index())),
    ))
}

/// The pixel area a face's object covers: its world bounding radius is half the
/// diagonal of the object's world-space scale (carried on the face entity's
/// [`GlobalTransform`] by the object's geometry holder), and its distance is from
/// the camera to the object.
fn face_pixel_area(
    metrics: &ScreenMetrics,
    transform: &GlobalTransform,
    camera_position: Vec3,
) -> f32 {
    let (scale, _rotation, translation) = transform.to_scale_rotation_translation();
    let radius = 0.5 * scale.length();
    let distance = camera_position.distance(translation);
    metrics.pixel_area(radius, distance)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_settings::SettingsStore;

    use super::{DEFAULT_LOD_FACTOR, SETTING_LOD_FACTOR};
    use sl_viewer_settings::ViewerSettings;

    /// The registered LOD factor defaults to the stock constant, so declaring
    /// the setting alone changes no behaviour.
    #[test]
    fn lod_factor_registers_at_stock_default() {
        let store = SettingsStore::new();
        let mut settings = ViewerSettings::from_store_for_test(store);
        super::register_settings(&mut settings);
        assert_eq!(
            settings.store().get_f32(SETTING_LOD_FACTOR).ok(),
            Some(DEFAULT_LOD_FACTOR)
        );
    }

    /// A volume ranks its level of detail by its scale weighted by its shape,
    /// as `LLVOVolume::calcLOD` does: a tall cylinder prim's height counts for
    /// nothing, a mesh of the same scale halves every axis, and both rank
    /// smaller than the unweighted scale length the pass used to take.
    #[test]
    fn lod_radius_weighs_the_scale_by_the_volume_shape() {
        use crate::objects::{ObjectCategory, ObjectDebugInfo};
        use sl_client_bevy::{PrimShapeParams, Uuid};

        let scale = [1.0, 1.0, 10.0];
        let info = ObjectDebugInfo::new(
            Uuid::nil(),
            None,
            scale,
            [0.0; 3],
            PrimShapeParams {
                path_curve: 0x10,
                profile_curve: 0x00,
                ..PrimShapeParams::default()
            },
        );
        let cylinder = super::lod_radius(ObjectCategory::Prim, &info);
        let mesh = super::lod_radius(ObjectCategory::Mesh, &info);
        assert!((cylinder - 0.72_f32.sqrt()).abs() < 1.0e-5, "{cylinder}");
        assert!((mesh - 0.5 * 102.0_f32.sqrt()).abs() < 1.0e-5, "{mesh}");
    }
}
