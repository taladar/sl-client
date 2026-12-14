//! Water-relative transparency ordering (`viewer-particle-water-ordering`), the
//! **pre-water pass** the refracting water surface is built on
//! (`viewer-water-surface-alpha-not-refraction`) — translucent content below the
//! surface is drawn before the water, in a pass of its own, so it is in the screen
//! copy the water refracts — and the **sky-backdrop bucket**
//! (`viewer-nametags-occluded-by-clouds`), which keeps the camera-anchored sun,
//! moon, star, and cloud backdrops behind every world-anchored transparent overlay
//! instead of on top of them (the crate-private `SkyBackdrop` marker) — and the
//! **text-overlay carve-out** (`viewer-nametags-refracted-by-distant-water`), which
//! keeps name tags and floating text out of the early passes altogether
//! ([`WorldTextOverlay`]), because the reference draws that text after the whole 3D
//! scene rather than inside its alpha pools.
//!
//! **The problem this started as.** Bevy draws the whole [`Transparent3d`] phase
//! back-to-front by each item's *mesh centre*. The water plane follows the camera,
//! so its centre is always near the eye and the whole plane sorted last (on top) —
//! painting out a fountain's spray in front of it, exactly the decades-old
//! reference-viewer artifact this viewer must not reproduce. A single region-sized
//! (or endless) plane cannot be sorted per region either, so no per-object centre
//! sort can place it correctly.
//!
//! **The fix, and what it became.** The reference splits its alpha pool by the
//! region water height into `POOL_ALPHA_PRE_WATER` → `POOL_WATER` →
//! `POOL_ALPHA_POST_WATER`. This module ports that split. Every [`Transparent3d`]
//! item — particles, translucent prims, whoever queued them — is bucketed by which
//! side of the water surface its centre is on **relative to that view's eye**, and
//! `sort_transparent_by_water` re-sorts each view's phase by `(bucket, backdrop
//! order, distance)` in [`RenderSystems::PhaseSort`], after Bevy's own
//! [`sort_phase_system::<Transparent3d>`](sort_phase_system) has recomputed the
//! distances. The far-side items therefore sit at the head of the phase, in
//! back-to-front order.
//!
//! Relative to the eye, not simply below the surface: the reference clips its two
//! alpha pools against the water plane with a `waterSign` it *flips* when the camera
//! is submerged (`lldrawpoolalpha.cpp:151`), so the pre-water pool always holds what
//! is on the far side of the surface from the eye. Without that flip a submerged
//! camera hands the translucency in front of it to the pre-water pass, and the sea —
//! opaque and depth-writing, over an object that wrote no depth — paints straight
//! over it (`viewer-underwater-translucent-drawn-behind-surface`).
//!
//! The water itself is no longer in this phase at all. It renders in Bevy's
//! [`Transmissive3d`](bevy::pbr::Transmissive3d) phase, opaque
//! and depth-writing, sampling the screen copy Bevy takes at the start of that pass
//! — which is what the reference's water does with its own copy
//! (`lldrawpoolwater.cpp:116`). That copy is taken *after* the opaque and alpha-mask
//! passes and *before* [`Transparent3d`], and the far-side translucency has to be
//! inside it or it is simply lost behind an opaque sea. So this module also draws
//! it, early:
//!
//! - `pre_water_transparent_pass_3d` runs in the `Core3d` main pass after the
//!   opaque pass and before the transmissive one, and renders the far-side head
//!   of each view's phase — the reference's `POOL_ALPHA_PRE_WATER`.
//! - `sky_backdrop_pass_3d` runs just before it (and before the water haze, which
//!   orders itself between the two) and renders the backdrop bucket, for the same
//!   reason the reference draws its WL sky pool in the deferred stage: the haze
//!   fogs a backdrop by the *empty depth* it leaves behind, which is what makes
//!   the clouds disappear under the sea.
//! - `suppress_pre_water_items` then empties those items' batch ranges **for that
//!   view**, which is what
//!   [`SortedRenderPhase::render_range`](bevy::render::render_phase::SortedRenderPhase::render_range)
//!   skips on, so Bevy's own transparent pass draws only the rest and nothing is
//!   drawn twice. The batching systems rewrite the range of every batch's first
//!   item each frame (`batch_and_prepare_sorted_render_phase`), so this needs no
//!   undoing — and the items stay in the phase, which matters because they are
//!   *retained* there: removing one would drop it until its entity became visible
//!   again. That only adds up while no batch crosses a prefix's end, which
//!   `EarlyDraw` sees to: each early bucket's material items draw with a draw
//!   function of their own, and a change of draw function ends a batch.
//!   Both systems are per view: Bevy runs the whole `Core3d` schedule once for each
//!   view, and suppressing across *all* views let the first one to run empty the
//!   ranges of views whose pass had not drawn yet, losing their far-side
//!   translucency outright (`viewer-underwater-name-tags-not-drawn`).
//!
//! **What this does and does not fix.** Combined with the water's depth write it is
//! per-pixel correct for the common cases: translucent content beyond the surface is
//! composited before the water and comes back through the refraction, and content on
//! the eye's own side (a fountain plume, a particle cloud) is occluded per pixel
//! where it dips behind the surface. It is **per-object** for the bucket assignment,
//! so a single large translucent prim that straddles the waterline is classified
//! whole by its centre (reference parity — the reference is per spatial-group,
//! likewise not per-pixel); a genuinely per-pixel split of one straddling mesh would
//! need order-independent transparency or a clip-plane double-draw, a separate
//! future effort.

use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::math::FloatOrd;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::render_overrides::RenderOverrides;
use bevy::ecs::query::ROQueryItem;
use bevy::ecs::system::SystemParamItem;
use bevy::pbr::DrawMaterial;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics as _;
use bevy::render::extract_resource::ExtractResourcePlugin;
use bevy::render::render_phase::{
    AddRenderCommand as _, DrawFunctionId, DrawFunctions, PhaseItem, RenderCommand,
    RenderCommandResult, TrackedRenderPass, ViewSortedRenderPhases, sort_phase_system,
};
use bevy::render::render_resource::{RenderPassDescriptor, StoreOp};
use bevy::render::renderer::{RenderContext, ViewQuery};
use bevy::render::sync_world::{MainEntity, MainEntityHashMap, MainEntityHashSet};
use bevy::render::view::{ExtractedView, RetainedViewEntity, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Extract, Render, RenderApp, RenderSystems};
use core::marker::PhantomData;

use crate::water::{DEFAULT_WATER_HEIGHT, WaterLevel};
use crate::water_clip::{WaterClipSide, WaterClipTwin};
use sl_viewer_world_api::RiggedDrawOrder;
use sl_viewer_world_objects::name_tag_billboard::WorldTextOverlay;

/// The system set the pre-water translucency pass runs in, so the water haze
/// ([`crate::underwater_fog`]) can order itself before it without reaching for the
/// (private) system — the reference fogs the opaque scene first and draws its
/// pre-water alpha pool over the fogged result.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PreWaterPass;

/// The system set the sky-backdrop pass runs in, so the water haze can order itself
/// **after** it: a backdrop writes no depth, and it is the haze reading that empty
/// depth as the camera's far clip that fogs the clouds away under the sea.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SkyBackdropPass;

/// The sort bucket for translucent content on the **far side of the water surface
/// from the eye**: drawn first, in [`pre_water_transparent_pass_3d`], before the
/// water is drawn over it — so it is in the screen copy the water refracts rather
/// than hidden behind it. Below the surface while the camera is above it, and
/// *above* the surface while the camera is under it (see [`classify_bucket`]).
const PRE_WATER_BUCKET: u8 = 0;
/// The sort bucket for the camera-anchored sky backdrops ([`SkyBackdrop`]): drawn
/// before every world-anchored transparent overlay, because their depth is forced to
/// the far clip plane and their *centre* — the camera — makes Bevy's distance sort
/// place them last, on top of everything (`viewer-nametags-occluded-by-clouds`).
const BACKDROP_BUCKET: u8 = 1;
/// The sort bucket for translucent content on the **camera's own side** of the water
/// surface: left to Bevy's transparent pass, which runs after the water and
/// depth-tests against the depth the water wrote.
const POST_WATER_BUCKET: u8 = 2;
/// The sort bucket for the world-anchored **text overlays** ([`WorldTextOverlay`]:
/// name tags, their atlas pages, object floating text): after every piece of world
/// translucency, which is where the reference draws them — its text is not in an
/// alpha pool at all but in `render_ui`, after the whole 3D scene
/// (`LLHUDObject::renderAll()`, `llviewerdisplay.cpp`). Distance-sorted *within* the
/// bucket, so overlapping bubbles still composite near-over-far.
const TEXT_OVERLAY_BUCKET: u8 = 3;
/// The sort bucket for [`TransparentSortingInfo3d::AlwaysOnTop`] items: drawn after
/// everything else so they stay on top, as their name promises (selection
/// highlights and the like).
const ALWAYS_ON_TOP_BUCKET: u8 = 4;

/// The buckets must ascend pre-water → backdrop → post-water → text overlay →
/// always-on-top, because `sort_transparent_by_water` sorts by bucket ascending and
/// that is the order the items are drawn in — and because [`PreWaterSplit`] takes the
/// pre-water items to be a *prefix* of the sorted phase.
const _: () = assert!(
    PRE_WATER_BUCKET < BACKDROP_BUCKET
        && BACKDROP_BUCKET < POST_WATER_BUCKET
        && POST_WATER_BUCKET < TEXT_OVERLAY_BUCKET
        && TEXT_OVERLAY_BUCKET < ALWAYS_ON_TOP_BUCKET,
    "sort buckets must ascend pre-water < backdrop < post-water < text overlay < always-on-top"
);

/// Marks one of the camera-anchored **sky backdrops** — the sun / moon discs, the
/// star field, the cloud dome — and says where in the backdrop stack it belongs.
///
/// All three sit in the [`Transparent3d`] phase but are *not* world-anchored: their
/// fragment depth is forced to the far clip plane (`clouds.wesl`, `stars.wesl`) or,
/// for the discs, is a fixed 2000 m from the eye, and the meshes themselves are
/// centred on (or aimed from) the camera. Bevy sorts the phase by each item's mesh
/// centre, so a camera-centred dome has a sort distance of ~0 — the *nearest*
/// transparent object — and is drawn last, painting over every world-anchored
/// overlay in front of it (a name tag on a nearby avatar, hover text, a parcel
/// border, a particle system). [`BACKDROP_BUCKET`] takes them out of that sort
/// entirely and draws them, in the reference's own order, before the rest of the
/// phase.
///
/// The order is `LLDrawPoolWLSky::renderDeferred` (`lldrawpoolwlsky.cpp`): the sky
/// haze dome, then the heavenly bodies, then the stars, then the clouds. The sky
/// dome itself is opaque and so is drawn in the [`Opaque3d`](bevy::core_pipeline::core_3d::Opaque3d)
/// phase, before any of this; it needs no marker.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SkyBackdrop {
    /// The sun and moon discs — the reference's `renderHeavenlyBodies`, drawn first
    /// of the three so the stars twinkle over the moon and the clouds pass in front
    /// of the sun.
    HeavenlyBody,
    /// The star field — the reference's `renderStarsDeferred`.
    Stars,
    /// The cloud dome — the reference's `renderSkyCloudsDeferred`, drawn last of the
    /// backdrops (clouds occlude the sun, the moon, and the stars).
    Clouds,
}

impl SkyBackdrop {
    /// Where this backdrop sits in the backdrop stack: ascending is the order the
    /// reference draws them in, and therefore back to front.
    const fn draw_order(self) -> u8 {
        match self {
            Self::HeavenlyBody => 0,
            Self::Stars => 1,
            Self::Clouds => 2,
        }
    }
}

/// The [`SkyBackdrop`] of every backdrop entity, keyed by its main-world entity —
/// the render-world mirror `sort_transparent_by_water` looks each phase item up in.
///
/// Keyed by [`MainEntity`] rather than by the render-world entity because a
/// [`Transparent3d`] item's render entity is still `Entity::PLACEHOLDER` when the
/// phase is sorted (`queue_material_meshes` fills it in later, during batching); the
/// main entity is the half that is valid this early.
#[derive(Resource, Default, Debug)]
pub(crate) struct SkyBackdrops(MainEntityHashMap<SkyBackdrop>);

/// Mirror the main world's [`SkyBackdrop`] markers into the render world for
/// `sort_transparent_by_water`. A handful of entities, rebuilt each frame so a
/// despawned backdrop leaves nothing behind.
fn extract_sky_backdrops(
    mut backdrops: ResMut<SkyBackdrops>,
    markers: Extract<Query<(Entity, &SkyBackdrop)>>,
) {
    backdrops.0.clear();
    backdrops.0.extend(
        markers
            .iter()
            .map(|(entity, backdrop)| (MainEntity::from(entity), *backdrop)),
    );
}

/// Every [`WorldTextOverlay`] entity, keyed by its main-world entity — the
/// render-world mirror `sort_transparent_by_water` asks whether a phase item is an
/// overlay rather than world translucency.
///
/// Keyed by [`MainEntity`] for the same reason [`SkyBackdrops`] is: a
/// [`Transparent3d`] item's render entity is still `Entity::PLACEHOLDER` when the
/// phase is sorted.
#[derive(Resource, Default, Debug)]
pub(crate) struct WorldTextOverlays(MainEntityHashSet);

/// Mirror the main world's [`WorldTextOverlay`] markers into the render world.
///
/// Rebuilt each frame like [`extract_sky_backdrops`]: one entry per visible name
/// tag, per extra atlas page of one, and per object floating text — tens of
/// entities in a busy scene, and none once they despawn.
fn extract_world_text_overlays(
    mut overlays: ResMut<WorldTextOverlays>,
    markers: Extract<Query<Entity, With<WorldTextOverlay>>>,
) {
    overlays.0.clear();
    overlays.0.extend(markers.iter().map(MainEntity::from));
}

/// The [`RiggedDrawOrder`] of every rigged face and of its water-clip twin, keyed
/// by main-world entity for the same reason [`SkyBackdrops`] is.
#[derive(Resource, Default, Debug)]
pub(crate) struct RiggedDrawOrders(MainEntityHashMap<RiggedDrawOrder>);

/// Mirror the main world's [`RiggedDrawOrder`]s into the render world. A twin
/// draws the other half of its face, so it takes that face's place in the order.
fn extract_rigged_draw_orders(
    mut orders: ResMut<RiggedDrawOrders>,
    faces: Extract<Query<(Entity, &RiggedDrawOrder)>>,
    twins: Extract<Query<(Entity, &ChildOf), With<WaterClipTwin>>>,
) {
    orders.0.clear();
    orders.0.extend(
        faces
            .iter()
            .map(|(entity, order)| (MainEntity::from(entity), *order)),
    );
    for (twin, child_of) in &twins {
        if let Ok((_face, order)) = faces.get(child_of.parent()) {
            let _previous = orders.0.insert(MainEntity::from(twin), *order);
        }
    }
}

/// The order of two items within one bucket: rigged alpha first and in its
/// [`RiggedDrawOrder`], then everything else back to front, as the reference's
/// `LLDrawPoolAlpha::render` draws its rigged pass before its regular one.
const fn within_bucket_order(
    rigged: Option<RiggedDrawOrder>,
    distance: f32,
) -> (bool, Option<RiggedDrawOrder>, FloatOrd) {
    match rigged {
        Some(_) => (false, rigged, FloatOrd(0.0)),
        None => (true, None, FloatOrd(distance)),
    }
}

/// Where each view's sorted [`Transparent3d`] phase divides into the two prefixes
/// the viewer draws in passes of its own: the items on the far side of the water
/// surface from that view's eye (the reference's `POOL_ALPHA_PRE_WATER`), and the
/// sky backdrops behind them.
///
/// Counts rather than lists of items because the phase is a sorted `IndexMap`: each
/// prefix is addressable as a range, which is exactly what `render_range` takes.
#[derive(Clone, Copy, Debug, Default)]
struct PhasePrefixes {
    /// How many items lead the phase in the pre-water bucket.
    pre_water: usize,
    /// How many sky backdrops follow them.
    backdrops: usize,
}

impl PhasePrefixes {
    /// One past the last item drawn ahead of Bevy's own transparent pass — the end
    /// of the backdrop range, and the range the suppression empties.
    const fn drawn_early(self) -> usize {
        self.pre_water.saturating_add(self.backdrops)
    }
}

/// Each view's [`PhasePrefixes`].
///
/// Written by [`sort_transparent_by_water`], which has just put those items in front
/// by sorting on the bucket, and read by the systems that draw and then suppress
/// them.
#[derive(Resource, Default, Debug)]
pub(crate) struct PreWaterSplit(HashMap<RetainedViewEntity, PhasePrefixes>);

/// The material draw command `C` under a type of its own, which registers as a
/// [`DrawFunctionId`] of its own while drawing exactly what `C` draws.
///
/// The early passes draw a **prefix** of the phase and Bevy's transparent pass the
/// rest, with the prefix's batch ranges emptied in between. That only adds up if
/// no batch crosses a prefix's end. But Bevy's GPU batching merges a run of
/// adjacent items into one multi-draw batch whenever they share a pipeline, a
/// draw function and a material slab, which the faces of one translucent prim
/// always do — whichever side of the water each face is on. Such a batch is
/// recorded on its **first** item only (`SortedRenderBatchSet::flush`): every
/// other item keeps whatever batch range and indirect index it was left with by
/// an earlier frame, and `render_range` is meant never to read them, since it
/// steps over the batch's items after drawing its first. A batch that began in
/// the prefix and ran past its end broke that: the early pass drew it whole, and
/// Bevy's pass, finding the prefix emptied, came to the batch's later items one by
/// one and drew each again from its stale range — what that drew depended on what
/// the phase had been through, not on the scene, so a mirror rendered the same
/// scene differently after an earlier scene than in a new app
/// (`viewer-hero-probe-rig-reuse-carries-state`).
///
/// So an early-drawn material item carries one of these instead of `C` itself
/// ([`EarlyDrawFunctions`]): the draw function is part of the key Bevy batches on,
/// and a key that changes at a bucket's edge cuts the batch there.
struct EarlyDraw<C, const BUCKET: u8>(PhantomData<fn() -> C>);

impl<P: PhaseItem, C: RenderCommand<P>, const BUCKET: u8> RenderCommand<P>
    for EarlyDraw<C, BUCKET>
{
    type Param = C::Param;
    type ViewQuery = C::ViewQuery;
    type ItemQuery = C::ItemQuery;

    #[inline]
    fn render<'w>(
        item: &P,
        view: ROQueryItem<'w, '_, Self::ViewQuery>,
        entity: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        param: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        C::render(item, view, entity, param, pass)
    }
}

/// The material draw for a pre-water item.
type PreWaterDrawMaterial = EarlyDraw<DrawMaterial, PRE_WATER_BUCKET>;
/// The material draw for a sky backdrop.
type BackdropDrawMaterial = EarlyDraw<DrawMaterial, BACKDROP_BUCKET>;

/// The ids of Bevy's material draw function and of its two [`EarlyDraw`] twins,
/// which `sort_transparent_by_water` swaps between by each item's bucket.
///
/// Only material items need it: they are the only [`Transparent3d`] items Bevy
/// batches (a particle system or a gizmo has no mesh instance, and an item
/// without one always ends a batch).
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
struct EarlyDrawFunctions {
    /// Bevy's own `DrawMaterial`, which every item not drawn early wears.
    material: DrawFunctionId,
    /// [`PreWaterDrawMaterial`].
    pre_water: DrawFunctionId,
    /// [`BackdropDrawMaterial`].
    backdrop: DrawFunctionId,
}

impl EarlyDrawFunctions {
    /// The draw function an item drawing with `current` should wear in `bucket`
    /// (`None` when nothing is drawn early this frame): one of the three material
    /// draws by its bucket, and any other draw function unchanged.
    fn draw_function_for(self, bucket: Option<u8>, current: DrawFunctionId) -> DrawFunctionId {
        if current != self.material && current != self.pre_water && current != self.backdrop {
            return current;
        }
        match bucket {
            Some(PRE_WATER_BUCKET) => self.pre_water,
            Some(BACKDROP_BUCKET) => self.backdrop,
            Some(_) | None => self.material,
        }
    }
}

/// What the pre-water split is decided by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the render overrides, the
/// sea level the split is taken at, the sky backdrops and world-text overlays
/// that are pinned either side of it, and the water clip sides.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct SplitSources<'w> {
    /// The render overrides that can switch the split off.
    overrides: Res<'w, RenderOverrides>,
    /// The sea level the split is taken at; absent before the water exists.
    water_level: Option<Res<'w, WaterLevel>>,
    /// The sky backdrops, pinned behind everything.
    backdrops: Res<'w, SkyBackdrops>,
    /// The world-text overlays, pinned in front.
    overlays: Res<'w, WorldTextOverlays>,
    /// The water clip sides each view is on.
    clips: Res<'w, crate::water_clip::WaterClipSides>,
    /// The rigged faces' place in the rigged alpha pass.
    rigged: Res<'w, RiggedDrawOrders>,
}

/// Re-sort each view's [`Transparent3d`] phase by `(bucket, backdrop order,
/// distance)` so the translucency on the far side of the water surface leads the
/// phase, the sky backdrops follow it, and the translucency on the eye's own side
/// comes after them — with each bucket kept in Bevy's back-to-front distance order —
/// and record where the first two meet in [`PreWaterSplit`].
///
/// Runs in [`RenderSystems::PhaseSort`] after Bevy's
/// [`sort_phase_system::<Transparent3d>`](sort_phase_system), which has already
/// recomputed every item's `distance` this frame — so this pass reuses that distance
/// for the within-bucket order and only overrides the *across*-water order. Applied
/// to every view uniformly: a view with no water and no sky (the HUD camera) puts
/// everything in one bucket, leaving its order unchanged.
///
/// The split is **per view**, because which side of the surface is the far one is a
/// property of that view's eye: the main camera can be submerged while a reflection
/// probe's capture camera is not. A view whose `ExtractedView` this cannot resolve
/// falls back to an eye above the water, the state every view is in most of the time.
fn sort_transparent_by_water(
    sources: SplitSources,
    views: Query<&ExtractedView>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    mut split: ResMut<PreWaterSplit>,
    early_draws: Option<Res<EarlyDrawFunctions>>,
    mut last_kept_out: Local<Option<(usize, usize)>>,
) {
    let SplitSources {
        overrides,
        water_level,
        backdrops,
        overlays,
        clips,
        rigged,
    } = sources;
    let level = water_level.map_or(DEFAULT_WATER_HEIGHT, |water_level| water_level.0);
    // Each view's eye height, to resolve its side of the surface below.
    let eyes: HashMap<RetainedViewEntity, f32> = views
        .iter()
        .map(|view| {
            (
                view.retained_view_entity,
                view.world_from_view.translation().y,
            )
        })
        .collect();
    split.0.clear();
    // How many text overlays the carve-out kept out of the early passes this frame,
    // summed over every view. Logged when it changes, because it is the one number
    // that says whether a "the sea drew over my name tag" report is this ordering at
    // all: zero while the artifact is on screen means the tag was bucketed
    // post-water and something else is painting over it.
    let mut kept_out = 0_usize;
    // …and how many views the eye is under the surface in, since that is the state
    // that puts an *above*-water tag on the far side, and a third-person camera dips
    // under the sea without the picture obviously saying so.
    let mut submerged_views = 0_usize;
    for (view, phase) in phases.iter_mut() {
        let submerged = eyes.get(view).is_some_and(|eye| eye_submerged(*eye, level));
        if submerged {
            submerged_views = submerged_views.saturating_add(1);
        }
        // Decorate-sort: compute each item's `(bucket, backdrop order, distance)` key
        // exactly once (`sort_by_cached_key` is stable, like the `sort_by` it
        // replaces), instead of re-running the bucket lookup for both operands of
        // every comparison.
        phase.items.sort_by_cached_key(|_key, item| {
            let (bucket, order) = classify_bucket(
                item.sorting_info,
                level,
                submerged,
                backdrops.0.get(&item.entity.1).copied(),
                overlays.0.contains(&item.entity.1),
                clips.get(item.entity.1),
            );
            let within = within_bucket_order(rigged.0.get(&item.entity.1).copied(), item.distance);
            (bucket, order, within)
        });
        if overrides.pre_water_pass_disabled {
            // The A/B knob: leave the whole phase to Bevy's transparent pass, so a
            // suspected pre-water (or backdrop) artifact can be told from one in the
            // item itself. Nothing is drawn early, so nothing needs its batch cut.
            if let Some(draws) = early_draws.as_deref() {
                for item in phase.items.values_mut() {
                    item.draw_function = draws.draw_function_for(None, item.draw_function);
                }
            }
            continue;
        }
        let buckets: Vec<u8> = phase
            .items
            .values()
            .map(|item| {
                let overlay = overlays.0.contains(&item.entity.1);
                if overlay
                    && let TransparentSortingInfo3d::Sorted { mesh_center, .. } = item.sorting_info
                    && far_side_of_water(mesh_center.y, level, submerged)
                {
                    kept_out = kept_out.saturating_add(1);
                }
                classify_bucket(
                    item.sorting_info,
                    level,
                    submerged,
                    backdrops.0.get(&item.entity.1).copied(),
                    overlay,
                    clips.get(item.entity.1),
                )
                .0
            })
            .collect();
        if let Some(draws) = early_draws.as_deref() {
            for (item, bucket) in phase.items.values_mut().zip(&buckets) {
                item.draw_function = draws.draw_function_for(Some(*bucket), item.draw_function);
            }
        }
        let prefixes = count_prefixes(buckets.iter().copied());
        if prefixes.drawn_early() > 0 {
            split.0.insert(*view, prefixes);
        }
    }
    if *last_kept_out != Some((kept_out, submerged_views)) {
        *last_kept_out = Some((kept_out, submerged_views));
        debug!(
            "water ordering: {kept_out} world-text overlay(s) on the far side of the water \
             surface (level {level} m), kept out of the pre-water pass; \
             {submerged_views} view(s) with a submerged eye"
        );
    }
}

/// Count the two prefixes at the head of a sorted phase: the far-side translucency
/// (the [`PRE_WATER_BUCKET`] items), and the sky backdrops behind it.
///
/// Takes the buckets in phase order, which the sort has just put in ascending order,
/// so each prefix is a run and the second starts where the first stops. Split out of
/// [`sort_transparent_by_water`] so it can be tested without a render world — the
/// counts decide which items each early pass draws, and an off-by-one there either
/// drops a draw or draws one twice.
fn count_prefixes(buckets: impl Iterator<Item = u8>) -> PhasePrefixes {
    let mut prefixes = PhasePrefixes::default();
    let mut buckets = buckets.peekable();
    while buckets
        .next_if(|&bucket| bucket == PRE_WATER_BUCKET)
        .is_some()
    {
        prefixes.pre_water = prefixes.pre_water.saturating_add(1);
    }
    while buckets
        .next_if(|&bucket| bucket == BACKDROP_BUCKET)
        .is_some()
    {
        prefixes.backdrops = prefixes.backdrops.saturating_add(1);
    }
    prefixes
}

/// Whether an eye at height `eye` is under the water surface at `level` — the
/// reference's own test, which it asks of the eye rather than of the fragment
/// (`llsettingsvo.cpp:1128`, `eyedepth = camera.z - water_height; underwater =
/// eyedepth <= 0`), and the same one [`drive_water`](crate::water::drive_water)
/// makes to pick the water material's submerged parameters.
const fn eye_submerged(eye: f32, level: f32) -> bool {
    eye <= level
}

/// The bucket decision, and the within-bucket order for the backdrops: a sky
/// backdrop is a backdrop wherever the camera happens to be, an always-on-top item is
/// topmost, and any other sorted item is pre- or post-water by which side of the
/// surface its centre is on **relative to the eye**.
///
/// The pre-water bucket is the *far* side of the surface from the camera, not simply
/// the underwater side: it exists so that what the water refracts is already drawn
/// when the surface samples the screen. Submerged, the content below the surface is
/// no longer behind it but in front of it — drawing that early left it to be painted
/// over by the sea, which renders opaque and depth-writing while a translucent object
/// writes no depth of its own, so the object came back only as a refraction and
/// looked like it was beyond the surface
/// (`viewer-underwater-translucent-drawn-behind-surface`).
///
/// So the test flips with the eye. That is the reference's own `water_sign`
/// (`lldrawpoolalpha.cpp:151`): the pre-water pool clips to the negative side of the
/// water plane, `if (LLPipeline::sUnderWaterRender) water_sign *= -1.f;` — and
/// `LLPipeline::updateCull` flips its cull plane the same way ("camera is below
/// water, cull above water"). Content *on* the plane counts as the eye's own side
/// either way, so a surface-level object is drawn over the sea it sits on.
///
/// The backdrop test comes first because a backdrop's mesh centre is the *camera*:
/// left to the water test, the cloud dome and the star field would drop into the
/// pre-water bucket — and so into the pre-water pass, to be refracted by the water —
/// the moment the camera dipped under the surface.
const fn classify_bucket(
    sorting_info: TransparentSortingInfo3d,
    level: f32,
    submerged: bool,
    backdrop: Option<SkyBackdrop>,
    overlay: bool,
    clip: Option<WaterClipSide>,
) -> (u8, u8) {
    if let Some(backdrop) = backdrop {
        return (BACKDROP_BUCKET, backdrop.draw_order());
    }
    // A world-anchored **text overlay** ([`WorldTextOverlay`]: a name tag, one of
    // its extra atlas pages, an object's floating text) goes in its own bucket after
    // all world translucency, wherever its centre sits. It is not world translucency:
    // the reference draws this text from `render_ui`, after the whole 3D scene, so it
    // is never in the copy the sea refracts and never underneath the sea. Bucketed by
    // its centre it *would* be — a tag on the far side of the surface is drawn early,
    // smeared by the refraction and then painted over by the opaque, depth-writing sea
    // it wrote no depth against (`viewer-nametags-refracted-by-distant-water`; the
    // submerged eye put every above-water tag on the far side, and a prim's floating
    // text under the sea was lost the same way with the eye above it).
    //
    // Its own bucket rather than always-on-top so the tags keep Bevy's back-to-front
    // distance order among themselves: a [`TransparentSortingInfo3d::AlwaysOnTop`]
    // item sorts at `f32::NEG_INFINITY`, which would tie every tag in the scene and
    // leave overlapping bubbles to composite in insertion order.
    if overlay {
        return (TEXT_OVERLAY_BUCKET, 0);
    }
    // A **clipped** draw — one half of a face that straddles the surface
    // ([`crate::water_clip`]) — is bucketed by the side it keeps, not by where its
    // centre is. Its centre says nothing useful: both halves of a straddling face
    // share one, which is the whole reason it had to be split.
    if let Some(clip) = clip {
        let far_side = match clip {
            // The above-water half is beyond the surface only from under it.
            WaterClipSide::Above => submerged,
            WaterClipSide::Below => !submerged,
        };
        return if far_side {
            (PRE_WATER_BUCKET, 0)
        } else {
            (POST_WATER_BUCKET, 0)
        };
    }
    match sorting_info {
        TransparentSortingInfo3d::AlwaysOnTop => (ALWAYS_ON_TOP_BUCKET, 0),
        TransparentSortingInfo3d::Sorted { mesh_center, .. } => {
            if far_side_of_water(mesh_center.y, level, submerged) {
                (PRE_WATER_BUCKET, 0)
            } else {
                (POST_WATER_BUCKET, 0)
            }
        }
    }
}

/// Whether a point at height `height` is on the **far side** of the water surface at
/// `level` from an eye that is (or is not) `submerged` — the side the pre-water pass
/// draws, and the reference's flipped `water_sign`. Content *on* the plane counts as
/// the eye's own side either way.
const fn far_side_of_water(height: f32, level: f32, submerged: bool) -> bool {
    if submerged {
        height > level
    } else {
        height < level
    }
}

/// Draw the far-side head of each view's [`Transparent3d`] phase, between the
/// opaque pass and the transmissive one — the reference's `POOL_ALPHA_PRE_WATER`,
/// and the reason the water's screen copy has anything translucent in it.
///
/// Modelled on Bevy's own `main_transparent_pass_3d`: same colour attachment, same
/// loaded-and-stored depth attachment (the water has not been drawn yet, so this
/// depth-tests against opaque geometry only, which is what the reference's pre-water
/// pool does too).
fn pre_water_transparent_pass_3d(
    world: &World,
    view: EarlyPassView,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    split: Res<PreWaterSplit>,
    mut ctx: RenderContext,
) {
    draw_early_phase_range(
        "pre_water_transparent_pass_3d",
        |prefixes| 0..prefixes.pre_water,
        world,
        view,
        &phases,
        &split,
        &mut ctx,
    );
}

/// Draw each view's **sky backdrops** — the cloud dome, the star field, the sun and
/// moon discs — between the opaque pass and the water haze.
///
/// They are in the [`Transparent3d`] phase (they are alpha-blended), but they are not
/// alpha *content*: the reference draws its whole WL sky pool in the deferred stage,
/// before `doWaterHaze()` and before its alpha pools, and this is the same place.
/// It has to be, and the reason is the haze: a backdrop writes no depth, so the pixel
/// it paints still reads as *empty* depth, which the haze pass measures out to the
/// camera's far clip — four kilometres of water, submerged, which is exactly how the
/// reference makes clouds disappear when you are under the sea. Drawn after the haze
/// instead, they hang over the fog as bright wisps at the horizon, which is what a
/// submerged screenshot pair showed when the haze first moved ahead of the alpha
/// pools.
///
/// Above water nothing changes: a backdrop pixel's far-clip point is above the
/// surface (the eye is), so the haze's water-plane clip leaves it alone.
fn sky_backdrop_pass_3d(
    world: &World,
    view: EarlyPassView,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    split: Res<PreWaterSplit>,
    mut ctx: RenderContext,
) {
    draw_early_phase_range(
        "sky_backdrop_pass_3d",
        |prefixes| prefixes.pre_water..prefixes.drawn_early(),
        world,
        view,
        &phases,
        &split,
        &mut ctx,
    );
}

/// What both early passes query of their view: the camera and its attachments.
type EarlyPassView<'w, 's> = ViewQuery<
    'w,
    's,
    (
        &'static ExtractedCamera,
        &'static ExtractedView,
        &'static ViewTarget,
        &'static ViewDepthStencilTexture,
        Option<&'static MainPassResolutionOverride>,
    ),
>;

/// Draw one range of a view's sorted [`Transparent3d`] phase in a pass of its own,
/// with the same attachments Bevy's `main_transparent_pass_3d` uses: the colour
/// attachment loaded, and the depth attachment loaded and stored (Bevy's own comment
/// cites bevy#3776 — storing keeps wgpu from clearing the depth buffer).
///
/// `range` picks the range out of the view's [`PhasePrefixes`]; it is clamped to the
/// phase, since `render_range` panics on a range that is not.
fn draw_early_phase_range(
    label: &'static str,
    range: impl Fn(PhasePrefixes) -> core::ops::Range<usize>,
    world: &World,
    view: EarlyPassView,
    phases: &ViewSortedRenderPhases<Transparent3d>,
    split: &PreWaterSplit,
    ctx: &mut RenderContext,
) {
    let view_entity = view.entity();
    let (camera, extracted_view, target, depth, resolution_override) = view.into_inner();

    let Some(phase) = phases.get(&extracted_view.retained_view_entity) else {
        return;
    };
    let Some(&prefixes) = split.0.get(&extracted_view.retained_view_entity) else {
        return;
    };
    // Defensive: the split is recorded from this same phase in `PhaseSort`, but the
    // range must be in bounds or `render_range` panics.
    let items = phase.items.len();
    let range = range(prefixes);
    let range = range.start.min(items)..range.end.min(items);
    if range.is_empty() {
        return;
    }

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut render_pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: Some(depth.get_attachment(StoreOp::Store)),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    let pass_span = diagnostics.pass_span(&mut render_pass, label);

    if let Some(viewport) = bevy::camera::Viewport::from_viewport_and_override(
        camera.viewport.as_ref(),
        resolution_override,
    ) {
        render_pass.set_camera_viewport(&viewport);
    }

    if let Err(err) = phase.render_range(&mut render_pass, world, view_entity, range) {
        error!("error rendering the {label} range of the transparent phase: {err:?}");
    }

    pass_span.end(&mut render_pass);
}

/// Empty the batch range of every item the two early passes
/// ([`sky_backdrop_pass_3d`] and [`pre_water_transparent_pass_3d`]) have just drawn
/// **for this view**, so Bevy's transparent pass skips them rather than
/// drawing them a second time (translucent content drawn twice is blended twice,
/// and reads as too dense).
///
/// `render_range` skips an item whose batch range is empty, which is the only seam
/// Bevy offers here: the phase is drawn whole by one system we do not own, and the
/// items cannot be moved out of it because they are retained there across frames.
/// The batching systems assign every item a fresh range each frame
/// (`batch_and_prepare_sorted_render_phase`), so emptying one is undone before it is
/// ever read again.
///
/// **Per view, and that is load-bearing** (`viewer-underwater-name-tags-not-drawn`).
/// Bevy 0.19 runs the `Core3d` schedule once for *each* view — that is what
/// [`ViewQuery`] resolves against — and every view owns a separate phase with its own
/// item list and its own batch ranges. Suppressing across all of them meant the first
/// view to run zeroed the ranges of views whose pre-water pass had not run yet: their
/// pass then drew nothing (`render_range` skips an empty range) *and* their
/// transparent pass skipped the items too, so far-side translucency vanished
/// outright. The viewer has several views — the main camera, the HUD camera, and the
/// reflection-probe capture cameras, which cycle every frame — so which view lost its
/// far-side content came down to schedule order. Name tags showed it first, because a
/// submerged eye put every above-water tag on the far side and so into this prefix.
/// They cannot land here at all any more — the text-overlay carve-out
/// ([`WorldTextOverlay`]) keeps them post-water — but the per-view rule is what every
/// *other* piece of far-side translucency still depends on.
fn suppress_pre_water_items(
    view: ViewQuery<&ExtractedView>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    split: Res<PreWaterSplit>,
) {
    let retained_view_entity = view.into_inner().retained_view_entity;
    suppress_view_pre_water_items(&mut phases, &retained_view_entity, &split);
}

/// Empty the batch ranges of one view's two early prefixes — the body of
/// [`suppress_pre_water_items`], split out so a test can drive it for a chosen view
/// without a render app.
fn suppress_view_pre_water_items(
    phases: &mut ViewSortedRenderPhases<Transparent3d>,
    view: &RetainedViewEntity,
    split: &PreWaterSplit,
) {
    let Some(&prefixes) = split.0.get(view) else {
        return;
    };
    let Some(phase) = phases.get_mut(view) else {
        return;
    };
    for item in phase.items.values_mut().take(prefixes.drawn_early()) {
        *item.batch_range_mut() = 0..0;
    }
}

/// Wires the water-relative transparency ordering into the app: extract the
/// `WaterLevel`, the `SkyBackdrop` markers and the [`WorldTextOverlay`] markers into
/// the render world, add the re-sort after Bevy's transparent sort, and add the
/// pre-water pass and its suppression to the `Core3d` main pass. Add once, after
/// `DefaultPlugins`, like the other viewer render plugins.
#[derive(Debug, Default)]
pub struct TransparencyOrderPlugin;

impl Plugin for TransparencyOrderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderOverrides>().add_plugins((
            ExtractResourcePlugin::<WaterLevel>::default(),
            ExtractResourcePlugin::<RenderOverrides>::default(),
        ));
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<PreWaterSplit>()
            .init_resource::<SkyBackdrops>()
            .init_resource::<WorldTextOverlays>()
            .init_resource::<RiggedDrawOrders>()
            // The straddling-face split's mirror is read by the sort below, and
            // `init_resource` is idempotent — so the sort works whether or not
            // `crate::water_clip::WaterClipPlugin` is also added, and simply sees no
            // clipped draws when it is not.
            .init_resource::<crate::water_clip::WaterClipSides>()
            .add_systems(
                ExtractSchedule,
                (
                    extract_sky_backdrops,
                    extract_world_text_overlays,
                    extract_rigged_draw_orders,
                ),
            )
            .add_systems(
                Render,
                sort_transparent_by_water
                    .in_set(RenderSystems::PhaseSort)
                    .after(sort_phase_system::<Transparent3d>),
            )
            .add_systems(
                Core3d,
                (
                    // The sky backdrops first, and before the water haze
                    // ([`crate::underwater_fog`], which orders itself between the
                    // two sets): the reference draws its WL sky pool in the deferred
                    // stage, ahead of `doWaterHaze()` and of its alpha pools, and a
                    // backdrop only vanishes under the sea because the haze fogs the
                    // empty depth it leaves behind.
                    sky_backdrop_pass_3d.in_set(SkyBackdropPass),
                    // Then the far-side translucency, after the haze and before the
                    // water — the reference's `POOL_ALPHA_PRE_WATER`, which its haze
                    // likewise precedes.
                    (pre_water_transparent_pass_3d, suppress_pre_water_items)
                        .chain()
                        .in_set(PreWaterPass),
                )
                    .chain()
                    .in_set(Core3dSystems::MainPass)
                    .after(bevy::core_pipeline::core_3d::main_opaque_pass_3d)
                    .before(bevy::pbr::main_transmissive_pass_3d),
            );
    }

    /// Register the `EarlyDraw` twins of Bevy's material draw, here rather than in
    /// `build` because the material plugin registers the original in its own build.
    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_render_command::<Transparent3d, PreWaterDrawMaterial>()
            .add_render_command::<Transparent3d, BackdropDrawMaterial>();
        let ids = {
            let draw_functions = render_app
                .world()
                .resource::<DrawFunctions<Transparent3d>>()
                .read();
            (
                draw_functions.get_id::<DrawMaterial>(),
                draw_functions.get_id::<PreWaterDrawMaterial>(),
                draw_functions.get_id::<BackdropDrawMaterial>(),
            )
        };
        if let (Some(material), Some(pre_water), Some(backdrop)) = ids {
            render_app.insert_resource(EarlyDrawFunctions {
                material,
                pre_water,
                backdrop,
            });
        } else {
            // Without them a translucent prim straddling the water can be drawn
            // twice from stale batch data; say so rather than render it quietly.
            error!(
                "water ordering: Bevy's material draw function is not registered for \
                 Transparent3d, so the early passes cannot keep their batches apart"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]
    #![expect(
        clippy::arithmetic_side_effects,
        reason = "small literal fixture indices, nowhere near an overflow"
    )]

    use super::{
        ALWAYS_ON_TOP_BUCKET, BACKDROP_BUCKET, EarlyDrawFunctions, POST_WATER_BUCKET,
        PRE_WATER_BUCKET, PhasePrefixes, PreWaterSplit, SkyBackdrop, TEXT_OVERLAY_BUCKET,
        WaterClipSide, classify_bucket, count_prefixes, eye_submerged,
        suppress_view_pre_water_items,
    };
    use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d};
    use bevy::ecs::entity::Entity;
    use bevy::math::Vec3;
    use bevy::render::render_phase::{
        DrawFunctionId, PhaseItem as _, PhaseItemExtraIndex, ViewSortedRenderPhases,
    };
    use bevy::render::render_resource::CachedRenderPipelineId;
    use bevy::render::sync_world::MainEntity;
    use bevy::render::view::RetainedViewEntity;
    use pretty_assertions::assert_eq;

    /// [`classify_bucket`] for an **unclipped** item that is not a text overlay —
    /// the ordinary face, whose bucket comes from its centre. A helper so each test
    /// reads as the question it asks rather than carrying a `false` and a `None` for
    /// the carve-out and the straddling split it is not about.
    fn classify_bucket_4(
        sorting_info: TransparentSortingInfo3d,
        level: f32,
        submerged: bool,
        backdrop: Option<SkyBackdrop>,
    ) -> (u8, u8) {
        classify_bucket(sorting_info, level, submerged, backdrop, false, None)
    }

    /// [`classify_bucket`] for a [`WorldTextOverlay`] item — a name tag, one of its
    /// atlas pages, or an object's floating text.
    fn classify_overlay(
        sorting_info: TransparentSortingInfo3d,
        level: f32,
        submerged: bool,
    ) -> (u8, u8) {
        classify_bucket(sorting_info, level, submerged, None, true, None)
    }

    /// A `Sorted` sorting info centred at height `y` (the field the bucket reads).
    fn sorted_at(y: f32) -> TransparentSortingInfo3d {
        TransparentSortingInfo3d::Sorted {
            mesh_center: Vec3::new(0.0, y, 0.0),
            depth_bias: 0.0,
        }
    }

    /// A distinct entity for a test fixture, by index.
    fn entity(index: u32) -> Entity {
        Entity::from_raw_u32(index).expect("a small index is a valid entity")
    }

    /// A view key for a test fixture, by index.
    fn view(index: u32) -> RetainedViewEntity {
        RetainedViewEntity::new(MainEntity::from(entity(index)), None, 0)
    }

    /// A minimal [`Transparent3d`] item with a **non-empty** batch range, so a test
    /// can tell "suppressed" (emptied) from "left alone".
    fn phase_item(index: u32) -> Transparent3d {
        Transparent3d {
            sorting_info: sorted_at(0.0),
            distance: 0.0,
            pipeline: CachedRenderPipelineId::INVALID,
            entity: (entity(index), MainEntity::from(entity(index))),
            draw_function: DrawFunctionId(0),
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
        }
    }

    /// Two views, each with `items` items and a pre-water prefix of `below`.
    fn two_view_phases(
        items: u32,
        below: usize,
    ) -> (ViewSortedRenderPhases<Transparent3d>, PreWaterSplit) {
        let mut phases = ViewSortedRenderPhases::<Transparent3d>::default();
        let mut split = PreWaterSplit::default();
        for which in 0..2 {
            let key = view(which);
            phases.prepare_for_new_frame(key);
            let phase = phases.get_mut(&key).expect("the phase was just prepared");
            for index in 0..items {
                // Distinct entities per view, so the two phases do not share keys.
                phase.add_retained(phase_item(which * items + index));
            }
            split.0.insert(
                key,
                PhasePrefixes {
                    pre_water: below,
                    backdrops: 0,
                },
            );
        }
        (phases, split)
    }

    /// The batch ranges of one view's items, in phase order.
    fn ranges(
        phases: &ViewSortedRenderPhases<Transparent3d>,
        key: &RetainedViewEntity,
    ) -> Vec<std::ops::Range<u32>> {
        phases
            .get(key)
            .expect("the view has a phase")
            .items
            .values()
            .map(|item| item.batch_range().clone())
            .collect()
    }

    /// The two early prefixes are the two leading runs of the sorted phase, and
    /// nothing after them — the counts the backdrop pass and the pre-water pass draw
    /// their ranges from.
    #[test]
    fn the_prefixes_are_the_two_leading_runs() {
        let prefixes = count_prefixes(
            [
                PRE_WATER_BUCKET,
                PRE_WATER_BUCKET,
                BACKDROP_BUCKET,
                POST_WATER_BUCKET,
                ALWAYS_ON_TOP_BUCKET,
            ]
            .into_iter(),
        );
        assert_eq!((prefixes.pre_water, prefixes.backdrops), (2, 1));
        assert_eq!(prefixes.drawn_early(), 3);
    }

    /// A phase that leads with backdrops (nothing on the far side of the surface —
    /// the ordinary case above water with no translucency below it) still counts
    /// them: the backdrop run does not have to be preceded by anything.
    #[test]
    fn backdrops_count_without_a_pre_water_run() {
        let prefixes = count_prefixes([BACKDROP_BUCKET, POST_WATER_BUCKET].into_iter());
        assert_eq!((prefixes.pre_water, prefixes.backdrops), (0, 1));
    }

    /// A phase with neither leaves nothing to draw early, which is what keeps both
    /// early passes out of an ordinary frame.
    #[test]
    fn a_phase_with_no_early_content_draws_nothing_early() {
        let prefixes = count_prefixes([POST_WATER_BUCKET, ALWAYS_ON_TOP_BUCKET].into_iter());
        assert_eq!(prefixes.drawn_early(), 0);
    }

    /// The suppression covers **both** early prefixes: an item drawn by either early
    /// pass and left drawable would be blended a second time by Bevy's transparent
    /// pass.
    #[test]
    fn suppression_covers_the_backdrops_too() {
        let mut phases = ViewSortedRenderPhases::<Transparent3d>::default();
        let mut split = PreWaterSplit::default();
        let key = view(0);
        phases.prepare_for_new_frame(key);
        let phase = phases.get_mut(&key).expect("the phase was just prepared");
        for index in 0..4 {
            phase.add_retained(phase_item(index));
        }
        split.0.insert(
            key,
            PhasePrefixes {
                pre_water: 1,
                backdrops: 2,
            },
        );
        suppress_view_pre_water_items(&mut phases, &key, &split);
        assert_eq!(ranges(&phases, &key), vec![0..0, 0..0, 0..0, 0..1]);
    }

    /// Suppressing one view's pre-water prefix must leave **every other view's**
    /// batch ranges alone (`viewer-underwater-name-tags-not-drawn`).
    ///
    /// Bevy runs the `Core3d` schedule once per view, so the pre-water pass and this
    /// suppression run once per view too. Suppressing across all views meant the
    /// first view to run emptied the ranges of views whose pass had not run yet —
    /// and an item with an empty range is skipped by `render_range` *and* by Bevy's
    /// transparent pass, so those views lost their pre-water translucency
    /// altogether. Submerged name tags were the visible symptom.
    #[test]
    fn suppression_touches_only_its_own_view() {
        let (mut phases, split) = two_view_phases(3, 2);
        suppress_view_pre_water_items(&mut phases, &view(0), &split);
        assert_eq!(
            ranges(&phases, &view(0)),
            vec![0..0, 0..0, 0..1],
            "the drawn pre-water prefix of view 0 must be emptied",
        );
        assert_eq!(
            ranges(&phases, &view(1)),
            vec![0..1, 0..1, 0..1],
            "view 1's pass has not run yet, so its items must still be drawable",
        );
    }

    /// A view with no recorded split has nothing drawn early, so nothing is emptied.
    #[test]
    fn a_view_without_a_split_is_untouched() {
        let (mut phases, mut split) = two_view_phases(2, 2);
        split.0.remove(&view(0));
        suppress_view_pre_water_items(&mut phases, &view(0), &split);
        assert_eq!(ranges(&phases, &view(0)), vec![0..1, 0..1]);
    }

    /// With the eye above the surface, content is pre- or post-water by whether its
    /// centre reaches the water level; content exactly at the level counts as the
    /// eye's own side (drawn over the surface it sits on).
    #[test]
    fn a_dry_eye_buckets_what_is_under_the_surface_pre_water() {
        assert_eq!(
            classify_bucket_4(sorted_at(25.0), 20.0, false, None),
            (POST_WATER_BUCKET, 0)
        );
        assert_eq!(
            classify_bucket_4(sorted_at(15.0), 20.0, false, None),
            (PRE_WATER_BUCKET, 0)
        );
        assert_eq!(
            classify_bucket_4(sorted_at(20.0), 20.0, false, None),
            (POST_WATER_BUCKET, 0)
        );
    }

    /// Submerged, the sides swap: what is under the surface is now between the eye and
    /// it, so it belongs *after* the water — and what is above the surface is the far
    /// side the water refracts. This is the reference's `water_sign *= -1` when
    /// `sUnderWaterRender` (`lldrawpoolalpha.cpp:151`), and the fix for
    /// `viewer-underwater-translucent-drawn-behind-surface`: drawn pre-water, a
    /// submerged translucent object was painted over by the depth-writing sea and
    /// came back only as the refraction, looking like it sat beyond the surface.
    #[test]
    fn a_submerged_eye_swaps_the_sides() {
        assert_eq!(
            classify_bucket_4(sorted_at(15.0), 20.0, true, None),
            (POST_WATER_BUCKET, 0),
            "an object under the surface is between a submerged eye and it",
        );
        assert_eq!(
            classify_bucket_4(sorted_at(25.0), 20.0, true, None),
            (PRE_WATER_BUCKET, 0),
            "an object above the surface is what a submerged eye sees through it",
        );
        assert_eq!(
            classify_bucket_4(sorted_at(20.0), 20.0, true, None),
            (POST_WATER_BUCKET, 0),
            "an object on the surface stays on the eye's own side either way",
        );
    }

    /// The eye's side is the reference's own test of it: at the surface exactly, the
    /// eye counts as submerged (`eyedepth <= 0`, `llsettingsvo.cpp:1128`) — the same
    /// test `drive_water` makes for the water material's submerged parameters, so the
    /// sort and the surface never disagree about where the camera is.
    #[test]
    fn the_eye_counts_as_submerged_at_the_surface() {
        assert!(!eye_submerged(20.1, 20.0));
        assert!(eye_submerged(20.0, 20.0));
        assert!(eye_submerged(19.9, 20.0));
    }

    /// **A clipped half is bucketed by the side it keeps, not by its centre.**
    ///
    /// Both halves of a straddling face share one centre — that is exactly why the
    /// face had to be split ([`crate::water_clip`]) — so the centre cannot decide
    /// which pass either belongs in. The half beyond the surface goes pre-water to
    /// be refracted, the half in front of it goes post-water, and which is which
    /// flips with the eye, as the reference's `waterSign` does.
    #[test]
    fn a_clipped_half_is_bucketed_by_the_side_it_keeps() {
        // A centre on the *wrong* side of the level for every case below, so a
        // decision made from it would be visible as a failure here.
        let centre = sorted_at(15.0);
        for (submerged, above_bucket, below_bucket) in [
            (false, POST_WATER_BUCKET, PRE_WATER_BUCKET),
            (true, PRE_WATER_BUCKET, POST_WATER_BUCKET),
        ] {
            assert_eq!(
                classify_bucket(
                    centre,
                    20.0,
                    submerged,
                    None,
                    false,
                    Some(WaterClipSide::Above)
                )
                .0,
                above_bucket,
                "the above-water half, eye submerged = {submerged}",
            );
            assert_eq!(
                classify_bucket(
                    centre,
                    20.0,
                    submerged,
                    None,
                    false,
                    Some(WaterClipSide::Below)
                )
                .0,
                below_bucket,
                "the below-water half, eye submerged = {submerged}",
            );
        }
    }

    /// A sky backdrop stays a backdrop even if something clipped it — the backdrop
    /// test comes first, and must, since a camera-anchored dome has no meaningful
    /// side of the surface at all.
    #[test]
    fn a_backdrop_outranks_a_clip() {
        assert_eq!(
            classify_bucket(
                sorted_at(15.0),
                20.0,
                false,
                Some(SkyBackdrop::Clouds),
                false,
                Some(WaterClipSide::Above),
            )
            .0,
            BACKDROP_BUCKET,
        );
    }

    /// An always-on-top item stays topmost, wherever it and the eye are relative to
    /// the water.
    #[test]
    fn always_on_top_stays_topmost() {
        for submerged in [false, true] {
            assert_eq!(
                classify_bucket_4(TransparentSortingInfo3d::AlwaysOnTop, 20.0, submerged, None),
                (ALWAYS_ON_TOP_BUCKET, 0)
            );
        }
    }

    /// A sky backdrop is a backdrop wherever the camera is — including under the
    /// water, where its camera-centred mesh centre would otherwise hand it to the
    /// pre-water pass to be refracted. True in both eye states, since the flip only
    /// swaps *which* height would have done that.
    #[test]
    fn a_backdrop_is_a_backdrop_under_water_too() {
        for backdrop in [
            SkyBackdrop::HeavenlyBody,
            SkyBackdrop::Stars,
            SkyBackdrop::Clouds,
        ] {
            for height in [25.0_f32, 15.0] {
                for submerged in [false, true] {
                    assert_eq!(
                        classify_bucket_4(sorted_at(height), 20.0, submerged, Some(backdrop)).0,
                        BACKDROP_BUCKET,
                        "{backdrop:?} at {height} m must stay a backdrop",
                    );
                }
            }
        }
    }

    /// The backdrops draw in the reference's own order
    /// (`LLDrawPoolWLSky::renderDeferred`): heavenly bodies, then stars, then clouds
    /// — so the clouds pass in front of the sun rather than behind it.
    #[test]
    fn backdrops_draw_in_the_reference_order() {
        let mut order = [
            classify_bucket_4(sorted_at(25.0), 20.0, false, Some(SkyBackdrop::Clouds)),
            classify_bucket_4(
                sorted_at(25.0),
                20.0,
                false,
                Some(SkyBackdrop::HeavenlyBody),
            ),
            classify_bucket_4(sorted_at(25.0), 20.0, false, Some(SkyBackdrop::Stars)),
        ];
        order.sort_unstable();
        assert_eq!(
            order,
            [
                classify_bucket_4(
                    sorted_at(25.0),
                    20.0,
                    false,
                    Some(SkyBackdrop::HeavenlyBody)
                ),
                classify_bucket_4(sorted_at(25.0), 20.0, false, Some(SkyBackdrop::Stars)),
                classify_bucket_4(sorted_at(25.0), 20.0, false, Some(SkyBackdrop::Clouds)),
            ],
        );
    }

    /// The pre-water bucket must sort first, because the pre-water pass takes those
    /// items to be a prefix of the phase and draws them by range; the backdrops must
    /// then precede the post-water content, which is the whole point of the bucket
    /// (a name tag in front of a cloudy sky must not be painted over by the clouds).
    /// If a reordering of the constants ever broke either, the pass would draw the
    /// wrong items — this is the runtime companion to the compile-time assert on the
    /// constants.
    #[test]
    fn pre_water_leads_and_backdrops_precede_the_world() {
        let mut buckets = [
            classify_bucket_4(TransparentSortingInfo3d::AlwaysOnTop, 20.0, false, None).0,
            classify_bucket_4(sorted_at(25.0), 20.0, false, None).0,
            classify_bucket_4(sorted_at(25.0), 20.0, false, Some(SkyBackdrop::Clouds)).0,
            classify_bucket_4(sorted_at(15.0), 20.0, false, None).0,
            classify_overlay(sorted_at(25.0), 20.0, false).0,
        ];
        buckets.sort_unstable();
        assert_eq!(
            buckets,
            [
                PRE_WATER_BUCKET,
                BACKDROP_BUCKET,
                POST_WATER_BUCKET,
                TEXT_OVERLAY_BUCKET,
                ALWAYS_ON_TOP_BUCKET
            ],
            "sorting by bucket must run pre-water → backdrops → post-water → text → on top",
        );
    }

    /// A name tag or a prim's floating text is **never** pre-water, whichever side of
    /// the surface it and the eye are on (`viewer-nametags-refracted-by-distant-water`).
    ///
    /// Every one of these four cases is a real one: a tag below the level with the eye
    /// above it (an avatar standing in shallow water, or floating text on a submerged
    /// prim) and a tag above it with the eye below (the camera dipped under the sea
    /// while the avatar stands on the shore — third person over water does that
    /// readily) are the two the carve-out changes.
    #[test]
    fn a_text_overlay_is_never_drawn_before_the_water() {
        for submerged in [false, true] {
            for height in [25.0_f32, 15.0] {
                assert_eq!(
                    classify_overlay(sorted_at(height), 20.0, submerged).0,
                    TEXT_OVERLAY_BUCKET,
                    "a text overlay at {height} m, eye submerged = {submerged}, must not be \
                     drawn into the screen copy the sea refracts",
                );
            }
        }
    }

    /// The carve-out is what makes the difference, not the heights: the same centres
    /// without the overlay marker still bucket by the water surface. Guards against a
    /// test that would pass with the carve-out deleted.
    #[test]
    fn the_same_centres_without_the_marker_still_bucket_by_the_water() {
        assert_eq!(
            classify_bucket_4(sorted_at(15.0), 20.0, false, None).0,
            PRE_WATER_BUCKET,
        );
        assert_eq!(
            classify_bucket_4(sorted_at(25.0), 20.0, true, None).0,
            PRE_WATER_BUCKET,
        );
    }

    /// Each early bucket draws its material items with a draw function of its own,
    /// so Bevy cuts every batch where a prefix ends; an item leaving the early
    /// buckets (or a frame with the split switched off) gets Bevy's own back; and a
    /// draw function that is not a material draw (particles, gizmos) is never
    /// touched, whatever its bucket.
    #[test]
    fn each_early_bucket_draws_with_its_own_material_draw() {
        let draws = EarlyDrawFunctions {
            material: DrawFunctionId(3),
            pre_water: DrawFunctionId(7),
            backdrop: DrawFunctionId(8),
        };
        let particles = DrawFunctionId(5);
        for current in [draws.material, draws.pre_water, draws.backdrop] {
            assert_eq!(
                draws.draw_function_for(Some(PRE_WATER_BUCKET), current),
                draws.pre_water
            );
            assert_eq!(
                draws.draw_function_for(Some(BACKDROP_BUCKET), current),
                draws.backdrop
            );
            for bucket in [POST_WATER_BUCKET, TEXT_OVERLAY_BUCKET, ALWAYS_ON_TOP_BUCKET] {
                assert_eq!(
                    draws.draw_function_for(Some(bucket), current),
                    draws.material
                );
            }
            assert_eq!(draws.draw_function_for(None, current), draws.material);
        }
        for bucket in [
            Some(PRE_WATER_BUCKET),
            Some(BACKDROP_BUCKET),
            Some(POST_WATER_BUCKET),
            None,
        ] {
            assert_eq!(draws.draw_function_for(bucket, particles), particles);
        }
    }

    /// A text overlay in the phase leaves the early prefixes empty, so neither early
    /// pass draws it and the suppression never empties its batch range — the property
    /// the two passes actually act on, one level up from the bucket itself.
    #[test]
    fn a_phase_of_text_overlays_draws_nothing_early() {
        let prefixes = count_prefixes(
            [
                classify_overlay(sorted_at(15.0), 20.0, false).0,
                classify_overlay(sorted_at(25.0), 20.0, true).0,
            ]
            .into_iter(),
        );
        assert_eq!(prefixes.drawn_early(), 0);
    }
}
