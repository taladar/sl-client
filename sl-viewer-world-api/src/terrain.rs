//! The region terrain the world layers share.
//!
//! The land and water patches the simulator streams, folded per region into
//! the heightfield the scene tessellates, the minimap shades and the camera
//! and movement code ask to stand on. One store, so a height read anywhere in
//! the viewer answers from the same patches.

#![expect(
    clippy::module_name_repetitions,
    reason = "`TerrainState` and `RegionTerrain` are what the whole viewer calls \
              them; renaming them to satisfy a style rule this codebase does not \
              follow would churn every call site"
)]

use std::collections::HashMap;

use bevy::prelude::*;
use sl_client_bevy::{RegionHandle, TerrainPatch, TextureKey};
use sl_terrain::TerrainComposition;
use sl_viewer_kit::coords::{bevy_to_sl_vec, region_handle_at, region_offset_bevy};

/// The number of ground ("detail") textures a region blends between.
pub const DETAIL_COUNT: usize = 4;

/// A patch's key: its region plus grid position within that region.
pub type PatchKey = (RegionHandle, u32, u32);

/// The edge of a standard land patch, metres: 16 one-metre cells.
const STANDARD_PATCH_METRES: f32 = 16.0;

/// The region edge length in metres, for the patch and region grid
/// arithmetic: a standard Second Life / OpenSim region is 256 m (16×16
/// patches of 16×16 cells).
const REGION_SIZE_METRES_U32: u32 = 256;

/// The height of the drawn ground at region-local `(x, y)` over the patch
/// `key` of `patches`, or `None` when that patch is not land or does not
/// cover the point.
///
/// The scene draws a patch as one vertex per sample, a metre apart, with each
/// one-metre cell split into two triangles along its south-west to
/// north-east diagonal ([`sample_height`] gives the vertices, the far edge
/// from the neighbouring patches). This interpolates over the same triangle,
/// so a point at this height lies on the ground as drawn: the nearest sample
/// alone is up to a cell's slope off it, which on a steep shore is a metre.
fn patch_height(
    patches: &HashMap<PatchKey, TerrainPatch>,
    key: PatchKey,
    patch: &TerrainPatch,
    x: f32,
    y: f32,
) -> Option<f32> {
    if !patch.layer.is_land() {
        return None;
    }
    let (region, patch_x, patch_y) = key;
    let span = f32::from(u16::try_from(patch.size).unwrap_or(u16::MAX));
    let x0 = f32::from(u16::try_from(patch_x).unwrap_or(u16::MAX)) * span;
    let y0 = f32::from(u16::try_from(patch_y).unwrap_or(u16::MAX)) * span;
    if x < x0 || y < y0 || x >= x0 + span || y >= y0 + span {
        return None;
    }
    // The floored offset into the patch, in `0..size`. The subtraction is
    // non-negative (guarded above) and below `size`, so the truncating cast
    // is exact.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the offset is in 0.0..size, so it fits u32 exactly"
    )]
    let (cell_x, cell_y) = ((x - x0).floor() as u32, (y - y0).floor() as u32);
    let last = patch.size.saturating_sub(1);
    let (cell_x, cell_y) = (cell_x.min(last), cell_y.min(last));
    let along_x = (x - x0 - f32::from(u16::try_from(cell_x).unwrap_or(u16::MAX))).clamp(0.0, 1.0);
    let along_y = (y - y0 - f32::from(u16::try_from(cell_y).unwrap_or(u16::MAX))).clamp(0.0, 1.0);
    let corner = |dx: u32, dy: u32| {
        sample_height(
            patches,
            region,
            patch_x,
            patch_y,
            patch.size,
            cell_x.saturating_add(dx),
            cell_y.saturating_add(dy),
        )
    };
    let south_west = corner(0, 0);
    let north_east = corner(1, 1);
    Some(if along_x >= along_y {
        // The south-east triangle: south-west, south-east, north-east.
        let south_east = corner(1, 0);
        south_west + along_x * (south_east - south_west) + along_y * (north_east - south_east)
    } else {
        // The north-west triangle: south-west, north-east, north-west.
        let north_west = corner(0, 1);
        south_west + along_y * (north_west - south_west) + along_x * (north_east - north_west)
    })
}

/// The ground height at extended grid cell (`x`, `y`) of patch (`patch_x`,
/// `patch_y`) in `region`: an own sample for `x`/`y` in `0..size`, or the shared
/// boundary sample (the extra `size` index) from the east / north / north-east
/// neighbour patch — which may be **another region's** patch when this patch sits
/// on its region's own far edge, so a sloped region border stitches to the
/// neighbouring region's real edge instead of stepping.
///
/// When the neighbour patch is not loaded yet (or there is genuinely no neighbour
/// — the outermost edge of the loaded world), the far edge **flat-extends** the
/// nearest real line along *only* the missing axis, keeping the other axis's real
/// value. That is what avoids the visible corner **fold**: an interior north-edge
/// patch's east far edge follows the (in-region) east neighbour's rising slope,
/// so its north-east corner must extend that same height northward, not collapse
/// to the patch's own clamped `(size-1, size-1)` cell. A truly void far edge is
/// then a flat 1 m lip; a border that later loads its neighbour rebuilds
/// seamlessly.
///
/// The scene's patch meshes take their vertices from here, and
/// [`TerrainState::land_height`] interpolates between them, so the two agree.
#[must_use]
pub fn sample_height(
    raw: &HashMap<PatchKey, TerrainPatch>,
    region: RegionHandle,
    patch_x: u32,
    patch_y: u32,
    size: u32,
    x: u32,
    y: u32,
) -> f32 {
    // The exact sample, crossing into the neighbouring region if this patch is on
    // its region's far edge.
    if let Some(height) = resolved_height(raw, region, patch_x, patch_y, size, x, y) {
        return height;
    }
    // No neighbour there. Flat-extend along the missing axis only, preferring to
    // keep whichever far edge *does* resolve (so the corner tracks the sloped
    // edge instead of folding down).
    let x_back = x.min(size.saturating_sub(1));
    let y_back = y.min(size.saturating_sub(1));
    if y == size
        && let Some(height) = resolved_height(raw, region, patch_x, patch_y, size, x, y_back)
    {
        return height;
    }
    if x == size
        && let Some(height) = resolved_height(raw, region, patch_x, patch_y, size, x_back, y)
    {
        return height;
    }
    // Both far edges void (or the diagonal corner): this patch's own clamped cell.
    resolved_height(raw, region, patch_x, patch_y, size, x_back, y_back).unwrap_or(0.0)
}

/// The stored height for extended grid cell (`x`, `y`) of patch (`patch_x`,
/// `patch_y`) in `region`, resolving the extra `size` far-edge index to the
/// neighbour patch — crossing into the adjacent **region**'s first patch when this
/// patch is on its region's far edge — or `None` when that patch is not loaded.
///
/// This is the exact (no-fallback) lookup [`sample_height`] tries first; the
/// per-axis flat-extension fallback lives in `sample_height` so this stays a pure
/// "is the real neighbour sample available?" query, reused for each flat-extend
/// step.
fn resolved_height(
    raw: &HashMap<PatchKey, TerrainPatch>,
    region: RegionHandle,
    patch_x: u32,
    patch_y: u32,
    size: u32,
    x: u32,
    y: u32,
) -> Option<f32> {
    let (shift_x, neighbour_x, local_x) = resolve_axis(patch_x, size, x);
    let (shift_y, neighbour_y, local_y) = resolve_axis(patch_y, size, y);
    let (global_x, global_y) = region.global_coordinates();
    let target = RegionHandle::from_global(
        global_x.saturating_add(shift_x),
        global_y.saturating_add(shift_y),
    );
    raw.get(&(target, neighbour_x, neighbour_y))
        .and_then(|patch| patch.value(local_x, local_y))
}

/// Resolve one axis of the extended `0..=size` sample grid to a
/// `(region_metre_shift, patch_index, local_offset)`: an owned sample (`shift 0`,
/// this patch) for `index` in `0..size`; the shared far-edge sample (`index ==
/// size`) borrows the next patch's first sample, staying in this region for an
/// interior patch or crossing into the next region (`shift == 256`, that
/// region's patch `0`) when this patch is the region's far-edge patch.
#[must_use]
pub const fn resolve_axis(patch: u32, size: u32, index: u32) -> (u32, u32, u32) {
    if index < size {
        return (0, patch, index);
    }
    let next = patch.saturating_add(1);
    // The region-local metre of the next patch's first sample; at (or past) the
    // region edge it belongs to the adjacent region's patch 0.
    if next.saturating_mul(size) < REGION_SIZE_METRES_U32 {
        (0, next, 0)
    } else {
        (REGION_SIZE_METRES_U32, 0, 0)
    }
}

/// The key of the standard 16 m patch that would cover region-local
/// `(x, y)`, for `x` and `y` non-negative and finite.
fn standard_patch_key(region: RegionHandle, x: f32, y: f32) -> Option<PatchKey> {
    let index = |metres: f32| {
        let index = (metres / STANDARD_PATCH_METRES).floor();
        (0.0..65_536.0).contains(&index).then(|| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "range-checked to 0..65536 just above"
            )]
            let index = index as u32;
            index
        })
    };
    Some((region, index(x)?, index(y)?))
}

/// Resolve the land height at region-local `(x, y)` from a patch map (the live
/// [`TerrainState::raw_patches`] or the retained [`TerrainState::land_cache`]).
/// `None` when no land patch in that map covers the point.
///
/// The standard 16 m patch is looked up by its key; a map holding patches of
/// another size is searched.
fn land_height_in(
    patches: &HashMap<PatchKey, TerrainPatch>,
    region: RegionHandle,
    x: f32,
    y: f32,
) -> Option<f32> {
    if let Some(height) = standard_patch_key(region, x, y).and_then(|key| {
        patches
            .get(&key)
            .and_then(|patch| patch_height(patches, key, patch, x, y))
    }) {
        return Some(height);
    }
    patches
        .iter()
        .filter(|&(&(patch_region, _, _), _patch)| patch_region == region)
        .find_map(|(key, patch)| patch_height(patches, *key, patch, x, y))
}

/// Per-region terrain-compositing state: the elevation bands and the
/// detail-texture keys requested for the region's shared splat material. The
/// material handle itself is machinery and lives beside the systems that build
/// it, keyed by the same region handle.
#[derive(Debug, Default)]
pub struct RegionTerrain {
    /// The region's terrain-compositing parameters, once its `RegionHandshake`
    /// has been seen; `None` until then (patches render with flat weights).
    pub composition: Option<TerrainComposition>,
    /// The texture key requested for each detail slot (`None` for a nil slot),
    /// used to route an arriving texture to the right material slot.
    pub detail_keys: [Option<TextureKey>; DETAIL_COUNT],
    /// Whether this region's detail textures have been requested yet.
    pub requested: bool,
}

/// Viewer-side terrain bookkeeping across the home region and its neighbours.
#[derive(Debug, Resource, Default)]
pub struct TerrainState {
    /// The scene origin: the region whose south-west corner is Bevy `(0, 0)`.
    /// Follows the root region so coordinates stay small near the camera.
    pub origin: Option<RegionHandle>,
    /// Per-region compositing state, keyed by region handle.
    pub regions: HashMap<RegionHandle, RegionTerrain>,
    /// The rendered entity for each patch; a repeat patch replaces its mesh.
    pub patches: HashMap<PatchKey, Entity>,
    /// The most recent raw patch for each key, kept so a patch's mesh can be
    /// rebuilt (with real weights, or when a neighbour arrives) after the fact.
    pub raw_patches: HashMap<PatchKey, TerrainPatch>,
    /// The **last known land patch** for each key, retained across a region
    /// teardown / rebuild (and, with the disk layer, across sessions) so
    /// [`Self::land_height`] can still answer while the live [`Self::raw_patches`]
    /// are gone — a region's ground height is stable, so a stale cached value is a
    /// far better ground-floor answer than `None`. This is what keeps the avatar
    /// ground floor (`physics.rs`) working through the login window and the
    /// region-disappears-then-rebuilds flicker, so the avatar does not fall through
    /// the terrain while its patches are absent. Land layers only.
    pub land_cache: HashMap<PatchKey, TerrainPatch>,
    /// A monotonically increasing counter bumped whenever height or compositing
    /// data changes (a patch arrives, a handshake's composition lands), so a
    /// derived consumer (the minimap's terrain backdrop) can cheaply notice
    /// staleness without hashing the patch maps.
    map_revision: u64,
    /// Per-region version of [`map_revision`](Self::map_revision), bumped only
    /// for the region whose data actually changed, so a per-region consumer (the
    /// parcel-border bands, which ground-follow) can rebuild only the terraformed
    /// / newly-streamed region instead of all of them.
    region_revisions: HashMap<RegionHandle, u64>,
}

impl TerrainState {
    /// The scene origin region (whose south-west corner is Bevy `(0, 0)`), or
    /// `None` before the first terrain patch arrives.
    #[must_use]
    pub const fn origin(&self) -> Option<RegionHandle> {
        self.origin
    }

    /// Despawn every rendered land patch and forget all per-region terrain state —
    /// the terrain half of the distant-teleport scene purge
    /// ([`Event::RegionChanged`](sl_client_bevy::SlSessionEvent)'s `world_reset`).
    /// The destination streams its terrain fresh. Drops the origin so the
    /// recentring pass re-anchors on the destination without a spurious camera
    /// shift. The region materials and the decoded-detail-texture cache are the
    /// world layer's to purge (a texture shared with the destination need not be
    /// refetched).
    pub fn purge(&mut self, commands: &mut Commands) {
        for (_key, entity) in self.patches.drain() {
            commands.entity(entity).try_despawn();
        }
        self.regions.clear();
        self.raw_patches.clear();
        self.map_revision = self.map_revision.wrapping_add(1);
        // The purged regions are gone; a re-streamed region restarts at revision
        // 1, which a stale per-region stamp (its pre-purge revision) will not
        // match, so its bands rebuild.
        self.region_revisions.clear();
        self.origin = None;
    }

    /// Despawn `region`'s rendered land patches and forget its live terrain —
    /// the terrain half of a neighbour's retirement
    /// ([`Event::NeighborRetired`](sl_client_bevy::SlSessionEvent)). The
    /// retained [`land_cache`](Self::land_cache) keeps its patches, as it does
    /// through a world reset: a stale ground height is still the better
    /// answer. Bumps the global revision, so the minimap's backdrop is rebuilt
    /// without the region; its own revision restarts from nothing, so a region
    /// that comes back reads as new to every per-region consumer.
    pub fn forget_region(&mut self, region: RegionHandle, commands: &mut Commands) {
        self.patches.retain(|&(patch_region, _, _), entity| {
            if patch_region != region {
                return true;
            }
            commands.entity(*entity).try_despawn();
            false
        });
        self.raw_patches
            .retain(|&(patch_region, _, _), _patch| patch_region != region);
        let _terrain = self.regions.remove(&region);
        let _revision = self.region_revisions.remove(&region);
        self.map_revision = self.map_revision.wrapping_add(1);
    }

    /// The terrain-data revision — bumped on every ingested patch and learned
    /// composition, so a derived map texture knows when to rebuild.
    #[must_use]
    pub const fn map_revision(&self) -> u64 {
        self.map_revision
    }

    /// This region's own terrain revision, bumped only when *its* height or
    /// compositing data changes; `0` before any of it has arrived.
    #[must_use]
    pub fn region_revision(&self, region: RegionHandle) -> u64 {
        self.region_revisions.get(&region).copied().unwrap_or(0)
    }

    /// Bump both the global [`map_revision`](Self::map_revision) and `region`'s
    /// per-region revision — call wherever `region`'s height / compositing data
    /// changes.
    pub fn bump_revision(&mut self, region: RegionHandle) {
        self.map_revision = self.map_revision.wrapping_add(1);
        let revision = self.region_revisions.entry(region).or_insert(0);
        *revision = revision.wrapping_add(1);
    }

    /// Every decoded land patch of `region`, for compositing a top-down map.
    pub fn land_patches_of(&self, region: RegionHandle) -> impl Iterator<Item = &TerrainPatch> {
        self.raw_patches.iter().filter_map(move |(key, patch)| {
            (key.0 == region && patch.layer.is_land()).then_some(patch)
        })
    }

    /// The terrain-compositing parameters of `region`, once its handshake has
    /// been seen.
    #[must_use]
    pub fn composition_of(&self, region: RegionHandle) -> Option<&TerrainComposition> {
        self.regions
            .get(&region)
            .and_then(|entry| entry.composition.as_ref())
    }

    /// The ground height at region-local metre position (`x`, `y`) in `region`,
    /// read from the nearest decoded land-patch cell, or `None` when that region's
    /// terrain has not been ingested (or the point is off-region / non-finite).
    ///
    /// A land patch holds `size`×`size` height samples spanning `size` metres (one
    /// sample per metre for a standard 16-cell patch), so cell `(⌊x⌋, ⌊y⌋)` within
    /// the patch is the nearest sample. Used by the physics dead-reckoning (P31.2)
    /// as the ground floor an extrapolating object is clamped to
    /// (`getMinAllowedZ`).
    #[must_use]
    pub fn land_height(&self, region: RegionHandle, x: f32, y: f32) -> Option<f32> {
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return None;
        }
        // The live patches first; fall back to the retained cache when they are
        // absent (a region mid-rebuild, or not yet streamed after login), so the
        // avatar ground floor keeps a stable answer instead of dropping to `None`.
        land_height_in(&self.raw_patches, region, x, y)
            .or_else(|| land_height_in(&self.land_cache, region, x, y))
    }

    /// The ground height under a Bevy-space `point`, as a Bevy `y` (the
    /// scene's heights are the regions' own, so it is the region height too):
    /// from the scene-origin region, or the neighbour on the grid the point
    /// lies over. `None` before the origin is known, and where no land patch
    /// covers the point.
    ///
    /// The origin region is asked first and with no bound on its extent, so
    /// a region wider than a grid cell answers for all of its own ground.
    #[must_use]
    pub fn ground_at(&self, point: Vec3) -> Option<f32> {
        let origin = self.origin?;
        let at = bevy_to_sl_vec(point);
        if let Some(height) = self.land_height(origin, at.x, at.y) {
            return Some(height);
        }
        let (origin_east, origin_north) = origin.global_coordinates();
        let region = region_handle_at(
            f64::from(origin_east) + f64::from(at.x),
            f64::from(origin_north) + f64::from(at.y),
        )?;
        let corner = region_offset_bevy(region, Some(origin));
        let local = bevy_to_sl_vec(Vec3::new(
            point.x - corner.x,
            point.y - corner.y,
            point.z - corner.z,
        ));
        self.land_height(region, local.x, local.y)
    }
}

impl crate::world_scoped::WorldScoped for TerrainState {
    fn purge_world(&mut self, _purge: crate::world_scoped::WorldPurge, commands: &mut Commands) {
        self.purge(commands);
    }
}

impl crate::region_scoped::RegionScoped for TerrainState {
    fn forget_region(&mut self, region: RegionHandle, commands: &mut Commands) {
        Self::forget_region(self, region, commands);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{PatchKey, TerrainState};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{RegionHandle, TerrainLayerType, TerrainPatch};

    /// The region and grid position the terrain test patches use.
    const KEY: PatchKey = (RegionHandle(0), 1, 2);

    /// A single-patch map for the land patch of the given edge size whose height
    /// is `f(x, y)`, at [`KEY`].
    fn one_patch_map(
        size: u32,
        mut height: impl FnMut(u32, u32) -> f32,
    ) -> HashMap<PatchKey, TerrainPatch> {
        let mut values = Vec::new();
        for y in 0..size {
            for x in 0..size {
                values.push(height(x, y));
            }
        }
        let (region, patch_x, patch_y) = KEY;
        let patch = TerrainPatch {
            region_handle: region,
            layer: TerrainLayerType::Land,
            patch_x,
            patch_y,
            size,
            values,
        };
        let mut map = HashMap::new();
        map.insert(KEY, patch);
        map
    }

    #[test]
    fn per_region_revision_bumps_only_its_region() {
        let mut state = TerrainState::default();
        let a = RegionHandle(256_000);
        let b = RegionHandle(256_256);
        assert_eq!(state.region_revision(a), 0);
        assert_eq!(state.region_revision(b), 0);

        state.bump_revision(a);
        state.bump_revision(a);
        assert_eq!(state.region_revision(a), 2, "region a bumped twice");
        assert_eq!(state.region_revision(b), 0, "region b left untouched");

        let global_before = state.map_revision();
        state.bump_revision(b);
        assert_eq!(state.region_revision(b), 1);
        assert_eq!(state.region_revision(a), 2, "bumping b leaves a alone");
        assert!(
            state.map_revision() > global_before,
            "the global revision advances on any per-region bump"
        );
    }

    /// A Bevy-space point finds the ground of the region it lies over: the
    /// origin region's for a point over it, the east neighbour's 256 m on,
    /// and nothing over a region with no ground or before the origin is
    /// known.
    #[test]
    fn ground_at_reads_the_region_under_a_scene_point() {
        let origin = RegionHandle((256_000_u64 << 32) | 256_000);
        let east = RegionHandle((256_256_u64 << 32) | 256_000);
        let mut state = TerrainState::default();
        let patch = |region: RegionHandle, height: f32| TerrainPatch {
            region_handle: region,
            layer: TerrainLayerType::Land,
            patch_x: 1,
            patch_y: 2,
            size: 16,
            values: vec![height; 256],
        };
        let _old = state
            .raw_patches
            .insert((origin, 1, 2), patch(origin, 21.0));
        let _old = state.raw_patches.insert((east, 1, 2), patch(east, 33.0));
        // Region (20, 35) is Bevy (20, _, -35).
        let over_origin = bevy::math::Vec3::new(20.5, 99.0, -35.5);
        let over_east = bevy::math::Vec3::new(276.5, 0.0, -35.5);
        assert_eq!(state.ground_at(over_origin), None, "no origin yet");
        state.origin = Some(origin);
        assert_eq!(state.ground_at(over_origin), Some(21.0));
        assert_eq!(state.ground_at(over_east), Some(33.0));
        assert_eq!(
            state.ground_at(bevy::math::Vec3::new(20.5, 0.0, 220.0)),
            None,
            "the region south of the origin has no ground"
        );
    }

    /// A retired neighbour's patches leave the scene and the live maps, its
    /// compositing entry and revision go, and the global revision moves on;
    /// the region the agent stands in and the retained land cache are kept.
    #[test]
    #[expect(
        clippy::expect_used,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]
    fn forgetting_a_region_drops_its_live_terrain_and_keeps_the_cache() {
        let home = RegionHandle((256_000_u64 << 32) | 256_000);
        let east = RegionHandle((256_256_u64 << 32) | 256_000);
        let mut world = bevy::prelude::World::new();
        let mut state = TerrainState::default();
        for region in [home, east] {
            let key = (region, 1, 2);
            let entity = world.spawn_empty().id();
            let _old = state.patches.insert(key, entity);
            let patch = TerrainPatch {
                region_handle: region,
                layer: TerrainLayerType::Land,
                patch_x: 1,
                patch_y: 2,
                size: 16,
                values: vec![22.0; 256],
            };
            let _old = state.raw_patches.insert(key, patch.clone());
            let _old = state.land_cache.insert(key, patch);
            let _old = state
                .regions
                .insert(region, super::RegionTerrain::default());
            state.bump_revision(region);
        }
        let entity_of = |state: &TerrainState, region| state.patches.get(&(region, 1, 2)).copied();
        let east_entity = entity_of(&state, east).expect("east has a patch");
        let home_entity = entity_of(&state, home).expect("home has a patch");
        let before = state.map_revision();

        state.forget_region(east, &mut world.commands());
        world.flush();

        assert!(
            world.get_entity(east_entity).is_err(),
            "east's patch despawned"
        );
        assert!(world.get_entity(home_entity).is_ok(), "home's patch kept");
        assert_eq!(entity_of(&state, east), None);
        assert!(!state.raw_patches.contains_key(&(east, 1, 2)));
        assert!(!state.regions.contains_key(&east));
        assert_eq!(state.region_revision(east), 0, "a return reads as new");
        assert_eq!(state.region_revision(home), 1);
        assert!(
            state.map_revision() > before,
            "the minimap backdrop rebuilds"
        );
        assert_eq!(
            state.land_height(east, 20.5, 35.5),
            Some(22.0),
            "the retained cache still answers the ground height"
        );
    }

    /// A patch of another size than the standard 16 m is still found.
    #[test]
    fn land_height_finds_a_patch_of_another_size() {
        let state = TerrainState {
            raw_patches: one_patch_map(32, |x, _y| f32::from(u16::try_from(x).unwrap_or(0))),
            ..TerrainState::default()
        };
        // Patch (1, 2) of 32 m spans x 32..64, y 64..96; sample (8, 6) is at
        // (40, 70).
        assert_eq!(state.land_height(RegionHandle(0), 40.0, 70.0), Some(8.0));
        // Between samples the height is interpolated along the ramp.
        assert_eq!(state.land_height(RegionHandle(0), 40.5, 70.0), Some(8.5));
    }

    #[test]
    fn land_height_falls_back_to_the_retained_cache() {
        let mut state = TerrainState::default();
        // A patch whose height is a recognisable function of the cell.
        let map = one_patch_map(16, |x, y| {
            100.0 + f32::from(u16::try_from(x + y).unwrap_or(0))
        });
        // Only in the retained cache — the live patches are gone (a region mid-
        // rebuild, or not yet streamed after login), so `raw_patches` misses.
        state.land_cache = map;
        // Point (20, 35) is sample (4, 3) of the patch at grid (1, 2): height
        // 100 + (4 + 3) = 107. The cache answers even with no live patch.
        let height = state.land_height(RegionHandle(0), 20.0, 35.0);
        assert!(
            height.is_some_and(|height| (height - 107.0).abs() <= 1.0e-4),
            "land_height should fall back to the retained cache, got {height:?}"
        );
        // A region with no cached patch still returns `None` (nothing to stand on).
        assert!(
            state
                .land_height(RegionHandle(999_000), 20.5, 35.5)
                .is_none()
        );
    }
}
