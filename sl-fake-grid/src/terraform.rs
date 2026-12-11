//! Terraforming: a viewer's brush strokes (`ModifyLand`), its undo
//! (`UndoLand`) and a bake of the region's ground, as OpenSim's terrain module
//! answers them (`terrain-editing`, 2026-10-18,
//! `book/src/gridspec/terrain.md` § Editing).
//!
//! A stroke moves the region's live heightmap
//! ([`crate::region_edits::RegionEdits::ground`]), and the patches it moved go
//! to every avatar in the region, the editor's own viewer included, at once.
//! The brushes are OpenSim's, ported line for line: the point form (a
//! zero-area rectangle) its `PaintBrushes` — a cosine sphere for raise and
//! lower, flatten reaching `√2` × the radius, revert reaching `√radius` because
//! `RevertSphere` divides by the radius rather than its square — and the area
//! form its `FloodBrushes`. Second Life's brushes are unmeasured (no test
//! account holds terraform rights on aditi, `gridspec-aditi-test-land`), so
//! both flavours draw with OpenSim's.
//!
//! Who may move a cell is OpenSim's `CanTerraformLand`: an estate manager or a
//! god anywhere, anybody else on a parcel that allows terraforming, that it
//! owns, or that its group owns where it holds "Bypass Edit Land Restriction".
//! A stroke nobody may make is ignored without a word, as both grids ignore it.
//! The region's terraform limits hold everybody but a god, counted from the
//! baked heightmap; OpenSim makes the region's owner a god
//! (`region_owner_is_god`), and the god side of this grid
//! ([`crate::god_powers`]) does the same. Two departures from OpenSim's own
//! limit pass, which scans 16-cell blocks from the stroke's corner and passes
//! its corners in the wrong order: here every patch the stroke moved is held to
//! the limits, which is what that pass does for a stroke inside one patch, the
//! case measured.
//!
//! Undo does nothing: OpenSim's handler is empty. A bake makes the ground as
//! it stands the heightmap a revert returns to and the limits count from, and
//! tells nobody.

use std::collections::BTreeSet;

use sl_proto::{
    AgentKey, LandBrushAction, LandEdit, OwnerKey, ParcelFlags, ParcelInfo, RegionIdentity,
    ServerEvent, TerrainPatch,
};

use crate::terrain::{Heightmap, PATCH_CELLS, TerrainFixture};
use crate::world::SceneFixtures;

/// The cells along each edge of a standard region's heightmap.
const SIDE: usize = 256;

/// The last cell index along a standard region's edge.
const LAST: usize = SIDE - 1;

/// [`PATCH_CELLS`] as an index.
const PATCH: usize = 16;

/// The region's terraform limits a stroke is held to: how far above and below
/// the baked heightmap a cell may be moved, in metres (`lower` negative).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Limits {
    /// How far above the baked heightmap a cell may go.
    pub(crate) raise: f32,
    /// How far below the baked heightmap a cell may go, as a negative delta.
    pub(crate) lower: f32,
}

/// Who is terraforming, as far as a stroke's rights go.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Terraformer<'a> {
    /// The agent making the stroke.
    pub(crate) agent: AgentKey,
    /// Whether it manages the region's estate (an estate owner does).
    pub(crate) estate_manager: bool,
    /// Whether it is a god in the region: a god may terraform anywhere, and
    /// the region's limits do not hold it.
    pub(crate) god: bool,
    /// Its groups and its powers in each.
    pub(crate) groups: &'a crate::groups::AgentGroups,
}

impl Terraformer<'_> {
    /// Whether it holds the estate's terraform rights everywhere: OpenSim's
    /// `GenericEstatePermission`.
    const fn everywhere(&self) -> bool {
        self.estate_manager || self.god
    }

    /// Whether it may terraform `parcel`: OpenSim's `CanTerraformLand` for one
    /// parcel.
    fn may_terraform(&self, parcel: &ParcelInfo) -> bool {
        if self.everywhere() || parcel.flags().contains(ParcelFlags::ALLOW_TERRAFORM) {
            return true;
        }
        match parcel.owner {
            OwnerKey::Agent(owner) => owner == self.agent,
            OwnerKey::Group(group) => self
                .groups
                .may(group, sl_proto::group_powers::LAND_ALLOW_EDIT_LAND),
        }
    }
}

/// Answers a drained `ModifyLand`, `UndoLand` or terrain bake for `who` in the
/// region `world` holds, over the ground `fixture` gave it: the patches the
/// event moved, which every avatar in the region is to be sent, the editor's
/// own viewer included; [`None`] when nothing moved or the event is not one of
/// these.
pub(crate) fn answer(
    world: &mut SceneFixtures,
    fixture: &TerrainFixture,
    identity: &RegionIdentity,
    who: &Terraformer<'_>,
    event: &ServerEvent,
) -> Option<Vec<TerrainPatch>> {
    match event {
        ServerEvent::ModifyLand { edit } => {
            let limits = (!who.god).then(|| {
                let limits = world.limits(identity);
                Limits {
                    raise: limits.terrain_raise_limit,
                    lower: limits.terrain_lower_limit,
                }
            });
            let moved = {
                let parcels = &world.parcels;
                // Cell by cell: the parcel under each.
                let per_cell = |x: usize, y: usize| {
                    who.everywhere()
                        || parcels
                            .iter()
                            .find(|parcel| parcel.contains_point(metre(x), metre(y)))
                            .is_some_and(|parcel| who.may_terraform(parcel))
                };
                let in_parcel;
                let may: &dyn Fn(usize, usize) -> bool = match edit.parcel {
                    // The area form naming a parcel: the parcel is the
                    // agent's to terraform or the stroke is nothing, and it
                    // moves only the parcel's own land.
                    Some(local_id) if !edit_is_point(edit) => {
                        let parcel = parcels.iter().find(|parcel| parcel.local_id == local_id)?;
                        if !who.may_terraform(parcel) {
                            tracing::debug!("a stroke over a parcel the agent may not terraform");
                            return None;
                        }
                        in_parcel =
                            move |x: usize, y: usize| parcel.contains_point(metre(x), metre(y));
                        &in_parcel
                    }
                    _ => &per_cell,
                };
                let (ground, baked) = world.edits.heights_and_baked(fixture);
                stroke(ground, baked, edit, may, limits)?
            };
            world.edits.moved.extend(moved);
            world
                .edits
                .take_moved_patches(fixture, identity.region_handle)
        }
        // OpenSim's `client_OnLandUndo` is empty, and nothing comes back.
        ServerEvent::UndoLand => None,
        // A bake is an estate command (`CanIssueEstateCommand`): silent, and
        // a resident's ignored.
        ServerEvent::TerrainBakeRequested => {
            if who.everywhere() {
                world.edits.bake();
            } else {
                tracing::debug!("a resident's terrain bake ignored, as both grids ignore it");
            }
            None
        }
        _other => None,
    }
}

/// Whether `edit` is the point form: a zero-area rectangle, painted with a
/// brush rather than flooded.
fn edit_is_point(edit: &LandEdit) -> bool {
    let area = edit.area;
    area.north.total_cmp(&area.south).is_eq() && area.east.total_cmp(&area.west).is_eq()
}

/// A cell index as region metres (indices are bounded by the region edge, so
/// the conversion is exact).
fn metre(index: usize) -> f32 {
    f32::from(u16::try_from(index).unwrap_or(u16::MAX))
}

/// A coordinate as the cell C# would index it: truncated toward zero, as
/// `(int)` truncates, then held inside the region.
fn cell(value: f32) -> usize {
    let held = value.trunc().clamp(0.0, metre(LAST));
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number held inside 0..=255 above"
    )]
    let index = held as usize;
    index
}

/// A double the reference narrows to a float, as `(float)` does.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "OpenSim narrows these doubles to floats; the values are small"
)]
const fn narrow(value: f64) -> f32 {
    value as f32
}

/// The heightmap a stroke paints on, noting every patch a cell of it moved
/// in.
struct Canvas<'map> {
    /// The ground.
    map: &'map mut Heightmap,
    /// The patches moved, by column and row.
    moved: BTreeSet<(u32, u32)>,
}

impl Canvas<'_> {
    /// The height at `(x, y)`.
    fn get(&self, x: usize, y: usize) -> f32 {
        self.map.get(x, y)
    }

    /// Sets the height at `(x, y)`, noting its patch when it moved.
    fn set(&mut self, x: usize, y: usize, height: f32) {
        if self.map.set(x, y, height) {
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                return;
            };
            let _new = self.moved.insert((x / PATCH_CELLS, y / PATCH_CELLS));
        }
    }
}

/// The cells a stroke may reach, inclusive on both ends.
#[derive(Debug, Clone, Copy)]
struct Reach {
    /// The westmost column.
    west: usize,
    /// The eastmost column.
    east: usize,
    /// The southmost row.
    south: usize,
    /// The northmost row.
    north: usize,
}

impl Reach {
    /// Every cell of the reach, column by column.
    fn cells(self) -> impl Iterator<Item = (usize, usize)> {
        (self.west..=self.east).flat_map(move |x| (self.south..=self.north).map(move |y| (x, y)))
    }
}

/// One stroke of `edit` on `ground`, toward `baked` for a revert, moving only
/// the cells `may` allows and holding the moved patches to `limits` where
/// there are any: the patches it moved. [`None`] when `may` allows no cell of
/// its reach, which OpenSim takes for no stroke at all.
pub(crate) fn stroke(
    ground: &mut Heightmap,
    baked: &Heightmap,
    edit: &LandEdit,
    may: &dyn Fn(usize, usize) -> bool,
    limits: Option<Limits>,
) -> Option<BTreeSet<(u32, u32)>> {
    let area = edit.area;
    let size = edit.brush_radius.to_metres();
    let reach = if edit_is_point(edit) {
        // OpenSim's box: the brush's radius around the point, rounded.
        Reach {
            west: cell(area.west - size + 0.5),
            east: cell(area.west + size + 0.5),
            south: cell(area.north - size + 0.5),
            north: cell(area.north + size + 0.5),
        }
    } else {
        Reach {
            west: cell(area.west),
            east: cell(area.east),
            south: cell(area.south),
            north: cell(area.north),
        }
    };
    if !reach.cells().any(|(x, y)| may(x, y)) {
        return None;
    }
    let mut canvas = Canvas {
        map: ground,
        moved: BTreeSet::new(),
    };
    let strength = edit.strength;
    if edit_is_point(edit) {
        let brush = Brush {
            x: area.west,
            y: area.south,
            height: edit.height,
            size,
            strength,
        };
        paint(&mut canvas, baked, edit.action, brush, reach, may);
    } else {
        flood(&mut canvas, baked, edit, reach, may);
    }
    if let Some(limits) = limits {
        hold_to_limits(&mut canvas, baked, limits);
    }
    Some(canvas.moved)
}

/// A paint brush's placement: OpenSim's `PaintEffect` arguments.
#[derive(Debug, Clone, Copy)]
struct Brush {
    /// The centre's east coordinate (`rx`).
    x: f32,
    /// The centre's north coordinate (`ry`).
    y: f32,
    /// The reference height a flatten levels to (`rz`).
    height: f32,
    /// The brush's radius in metres.
    size: f32,
    /// The stroke's strength (the wire's `Seconds`).
    strength: f32,
}

impl Brush {
    /// The square of the distance from the centre to `(x, y)`, as the
    /// brushes compute it.
    fn distance_squared(self, x: usize, y: usize) -> f32 {
        let dx = metre(x) - self.x;
        let dy = metre(y) - self.y;
        dx.mul_add(dx, dy * dy)
    }
}

/// The point form: one of OpenSim's `PaintBrushes`.
fn paint(
    canvas: &mut Canvas<'_>,
    baked: &Heightmap,
    action: LandBrushAction,
    brush: Brush,
    reach: Reach,
    may: &dyn Fn(usize, usize) -> bool,
) {
    let cells = || reach.cells().filter(|(x, y)| may(*x, *y));
    match action {
        // `RaiseSphere` and `LowerSphere`: a cosine sphere, nothing at or
        // past the radius; lower floors at zero.
        LandBrushAction::Raise | LandBrushAction::Lower => {
            let scale = 0.5 * core::f32::consts::PI / brush.size;
            for (x, y) in cells() {
                let r = f64::from(brush.distance_squared(x, y)).sqrt();
                let factor = narrow((r * f64::from(scale)).cos());
                if factor <= 0.0 {
                    continue;
                }
                let height = canvas.get(x, y);
                if action == LandBrushAction::Raise {
                    canvas.set(x, y, factor.mul_add(brush.strength, height));
                } else {
                    let lowered = (-factor).mul_add(brush.strength, height);
                    canvas.set(x, y, if lowered <= 0.0 { 0.0 } else { lowered });
                }
            }
        }
        // `FlattenSphere`: toward the reference height over `√2` × the
        // radius, all the way where the strength reaches one.
        LandBrushAction::Level => {
            let size = brush.size * 2.0 * brush.size;
            for (x, y) in cells() {
                let factor = brush.distance_squared(x, y) / size;
                if factor > 1.0 {
                    continue;
                }
                let factor = brush.strength * (1.0 - factor);
                let height = canvas.get(x, y);
                if factor >= 1.0 {
                    canvas.set(x, y, brush.height);
                } else {
                    canvas.set(x, y, (brush.height - height).mul_add(factor, height));
                }
            }
        }
        LandBrushAction::Smooth => smooth_sphere(canvas, brush, reach, may),
        // `NoiseSphere`: the region's Perlin field, scaled down toward the
        // radius.
        LandBrushAction::Noise => {
            let size = brush.size * brush.size;
            for (x, y) in cells() {
                let factor = brush.distance_squared(x, y) / size;
                if factor > 1.0 {
                    continue;
                }
                let factor = brush.strength * (1.0 - factor);
                let noise = narrow(region_noise(x, y));
                let height = canvas.get(x, y);
                canvas.set(x, y, noise.mul_add(factor, height));
            }
        }
        // `RevertSphere`: toward the baked heightmap, dividing by the radius
        // where the others divide by its square, so it reaches `√radius`.
        LandBrushAction::Revert => {
            if brush.strength < 0.0 {
                return;
            }
            let strength = brush.strength.min(1.0);
            for (x, y) in cells() {
                let factor = brush.distance_squared(x, y) / brush.size;
                if factor > 1.0 {
                    continue;
                }
                let factor = strength * (1.0 - factor);
                let height = canvas.get(x, y);
                canvas.set(x, y, height.mul_add(1.0 - factor, baked.get(x, y) * factor));
            }
        }
        // `LandBrushAction` is non-exhaustive; a brush nobody knows is
        // logged and ignored, as OpenSim logs an unknown one.
        _unknown => tracing::debug!("an unknown terrain brush {action:?}"),
    }
}

/// `SmoothSphere`: each cell pulled toward the mean of the square around it
/// (at most four cells each way), the pull fading to nothing at the radius,
/// and a cell that would sink to zero or below left where it is.
fn smooth_sphere(
    canvas: &mut Canvas<'_>,
    brush: Brush,
    reach: Reach,
    may: &dyn Fn(usize, usize) -> bool,
) {
    let around = cell(brush.size + 0.5).min(4);
    let size = brush.size * brush.size;
    let strength = brush.strength.min(1.0);
    let mut tweaks: Vec<(usize, usize, f32)> = Vec::new();
    for (x, y) in reach.cells().filter(|(x, y)| may(*x, *y)) {
        let factor = brush.distance_squared(x, y) / size;
        if factor > 1.0 {
            continue;
        }
        let factor = strength * (1.0 - factor);
        let mean = mean_around(canvas, x, around, y, around, Square::Closed);
        tweaks.push((x, y, factor * (canvas.get(x, y) - mean)));
    }
    for (x, y, tweak) in tweaks {
        if tweak == 0.0 {
            continue;
        }
        let height = canvas.get(x, y) - tweak;
        if height > 0.0 {
            canvas.set(x, y, height);
        }
    }
}

/// Whether the square a mean is taken over includes its north edge: the
/// smooth area brush's does not, an asymmetry of OpenSim's (`l < y + sy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Square {
    /// `y - n ..= y + n`.
    Closed,
    /// `y - n .. y + n`.
    OpenNorth,
}

/// The mean height of the cells within `dx` columns and `dy` rows of
/// `(x, y)` that lie in the region; [`None`]'s stand-in, `0.0`, for a square
/// that holds none.
fn mean_around(
    canvas: &Canvas<'_>,
    x: usize,
    dx: usize,
    y: usize,
    dy: usize,
    square: Square,
) -> f32 {
    let rows_end = match square {
        Square::Closed => y.saturating_add(dy).min(LAST),
        Square::OpenNorth => {
            let end = y.saturating_add(dy);
            if end == 0 || dy == 0 {
                return 0.0;
            }
            end.saturating_sub(1).min(LAST)
        }
    };
    let mut total = 0.0;
    let mut count: u16 = 0;
    for n in x.saturating_sub(dx)..=x.saturating_add(dx).min(LAST) {
        for l in y.saturating_sub(dy)..=rows_end {
            total += canvas.get(n, l);
            count = count.saturating_add(1);
        }
    }
    if count == 0 {
        0.0
    } else {
        total / f32::from(count)
    }
}

/// The area form: one of OpenSim's `FloodBrushes`, over the cells `may`
/// allows.
fn flood(
    canvas: &mut Canvas<'_>,
    baked: &Heightmap,
    edit: &LandEdit,
    reach: Reach,
    may: &dyn Fn(usize, usize) -> bool,
) {
    let strength = edit.strength;
    let cells: Vec<(usize, usize)> = reach.cells().filter(|(x, y)| may(*x, *y)).collect();
    match edit.action {
        // `FlattenArea`: toward the reference height, a twenty-fifth of the
        // strength a stroke.
        LandBrushAction::Level => {
            let strength = (strength * 0.04).min(1.0);
            for (x, y) in cells {
                let height = canvas.get(x, y);
                canvas.set(x, y, height.mul_add(1.0 - strength, edit.height * strength));
            }
        }
        // `RaiseArea`: the strength added everywhere.
        LandBrushAction::Raise => {
            for (x, y) in cells {
                let height = canvas.get(x, y);
                canvas.set(x, y, height + strength);
            }
        }
        // `LowerArea`: the strength taken away, floored at zero.
        LandBrushAction::Lower => {
            for (x, y) in cells {
                let height = canvas.get(x, y) - strength;
                canvas.set(x, y, height.max(0.0));
            }
        }
        // `NoiseArea`: the region's Perlin field at a twelfth and a half of
        // the strength.
        LandBrushAction::Noise => {
            let strength = strength * 0.08;
            for (x, y) in cells {
                let noise = narrow(region_noise(x, y));
                let height = canvas.get(x, y);
                canvas.set(x, y, noise.mul_add(strength, height));
            }
        }
        // `RevertArea`: toward the baked heightmap at twice the strength.
        LandBrushAction::Revert => {
            let strength = (strength * 2.0).min(1.0);
            for (x, y) in cells {
                let height = canvas.get(x, y);
                canvas.set(
                    x,
                    y,
                    height.mul_add(1.0 - strength, baked.get(x, y) * strength),
                );
            }
        }
        // `SmoothArea`: toward the mean of the square around each cell, at
        // most four cells each way and half the rectangle, the square open
        // to the north as OpenSim's is. A rectangle with no rows to average
        // over moves nothing, where OpenSim's divides by zero.
        LandBrushAction::Smooth => {
            let dx = reach.east.saturating_sub(reach.west).saturating_add(1) / 2;
            let dy = reach.north.saturating_sub(reach.south).saturating_add(1) / 2;
            let (dx, dy) = (dx.min(4), dy.min(4));
            let strength = (strength * 0.002).min(1.0);
            let means: Vec<(usize, usize, f32)> = cells
                .into_iter()
                .map(|(x, y)| (x, y, mean_around(canvas, x, dx, y, dy, Square::OpenNorth)))
                .collect();
            for (x, y, mean) in means {
                if mean == 0.0 {
                    continue;
                }
                let height = canvas.get(x, y);
                canvas.set(x, y, (1.0 - strength).mul_add(height, strength * mean));
            }
        }
        _unknown => tracing::debug!("an unknown terrain flood {:?}", edit.action),
    }
}

/// Holds every cell of every patch the stroke moved within `limits` of the
/// baked heightmap: OpenSim's `LimitChannelChanges`.
fn hold_to_limits(canvas: &mut Canvas<'_>, baked: &Heightmap, limits: Limits) {
    let patches: Vec<(u32, u32)> = canvas.moved.iter().copied().collect();
    for (patch_x, patch_y) in patches {
        let (Ok(patch_x), Ok(patch_y)) = (usize::try_from(patch_x), usize::try_from(patch_y))
        else {
            continue;
        };
        let (west, south) = (patch_x.saturating_mul(PATCH), patch_y.saturating_mul(PATCH));
        for x in west..west.saturating_add(PATCH).min(SIDE) {
            for y in south..south.saturating_add(PATCH).min(SIDE) {
                let floor = baked.get(x, y);
                let delta = canvas.get(x, y) - floor;
                if delta > limits.raise {
                    canvas.set(x, y, floor + limits.raise);
                } else if delta < limits.lower {
                    canvas.set(x, y, floor + limits.lower);
                }
            }
        }
    }
}

/// The region's noise field at the cell `(x, y)`: OpenSim's
/// `TerrainUtil.PerlinNoise2D(x / 256, y / 256, 8, 1.0)`.
fn region_noise(x: usize, y: usize) -> f64 {
    let side = f64::from(metre(SIDE));
    perlin_noise_2d(
        f64::from(metre(x)) / side,
        f64::from(metre(y)) / side,
        8,
        1.0,
    )
}

/// OpenSim's `TerrainUtil.PerlinNoise2D`: `octaves` of interpolated noise,
/// each at twice the frequency and `persistence` times the amplitude of the
/// one before.
fn perlin_noise_2d(x: f64, y: f64, octaves: i32, persistence: f64) -> f64 {
    (0..octaves).fold(0.0, |total, octave| {
        let frequency = 2.0_f64.powi(octave);
        let amplitude = persistence.powi(octave);
        interpolated_noise(x * frequency, y * frequency).mul_add(amplitude, total)
    })
}

/// A double truncated to an `int`, as C#'s `(int)` truncates.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "C#'s (int) truncation, which the noise is built on; the values are small"
)]
const fn truncate(value: f64) -> i32 {
    value as i32
}

/// OpenSim's `TerrainUtil.Noise`: an integer hash of the lattice point,
/// wrapping as C#'s unchecked `int` arithmetic wraps, scaled into `-1..=1`.
fn lattice_noise(x: f64, y: f64) -> f64 {
    let n = truncate(x).wrapping_add(truncate(y * 749.0));
    let n = n.wrapping_shl(13) ^ n;
    let hashed = n
        .wrapping_mul(n.wrapping_mul(n).wrapping_mul(15_731).wrapping_add(789_221))
        .wrapping_add(1_376_312_589)
        & 0x7fff_ffff;
    1.0 - f64::from(hashed) / 1_073_741_824.0
}

/// OpenSim's `TerrainUtil.SmoothedNoise1`: the lattice point's noise blended
/// with its eight neighbours'.
fn smoothed_noise(x: f64, y: f64) -> f64 {
    let corners = (lattice_noise(x - 1.0, y - 1.0)
        + lattice_noise(x + 1.0, y - 1.0)
        + lattice_noise(x - 1.0, y + 1.0)
        + lattice_noise(x + 1.0, y + 1.0))
        / 16.0;
    let sides = (lattice_noise(x - 1.0, y)
        + lattice_noise(x + 1.0, y)
        + lattice_noise(x, y - 1.0)
        + lattice_noise(x, y + 1.0))
        / 8.0;
    let centre = lattice_noise(x, y) / 4.0;
    corners + sides + centre
}

/// OpenSim's `TerrainUtil.Interpolate`: linear, `z` of the way from `x` to
/// `y`.
fn interpolate(x: f64, y: f64, z: f64) -> f64 {
    x.mul_add(1.0 - z, y * z)
}

/// OpenSim's `TerrainUtil.InterpolatedNoise`: the smoothed noise of the four
/// lattice points around `(x, y)`, interpolated between them.
fn interpolated_noise(x: f64, y: f64) -> f64 {
    let whole_x = f64::from(truncate(x));
    let whole_y = f64::from(truncate(y));
    let (fraction_x, fraction_y) = (x - whole_x, y - whole_y);
    let v1 = smoothed_noise(whole_x, whole_y);
    let v2 = smoothed_noise(whole_x + 1.0, whole_y);
    let v3 = smoothed_noise(whole_x, whole_y + 1.0);
    let v4 = smoothed_noise(whole_x + 1.0, whole_y + 1.0);
    interpolate(
        interpolate(v1, v2, fraction_x),
        interpolate(v3, v4, fraction_x),
        fraction_y,
    )
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;
    use sl_proto::{LandBrushAction, LandBrushSize, LandEdit, TerraformArea};

    use super::{Limits, stroke};
    use crate::terrain::{Heightmap, TerrainFixture};

    /// Flat ground at 20 m.
    fn flat() -> Heightmap {
        Heightmap::of(&TerrainFixture::flat(20.0))
    }

    /// A point-form stroke of `action` at the middle of patch (8, 8) with the
    /// large brush.
    fn point(action: LandBrushAction, strength: f32, height: f32) -> LandEdit {
        LandEdit {
            action,
            brush_radius: LandBrushSize::Large.into(),
            strength,
            height,
            parcel: None,
            area: TerraformArea::point(136.0, 136.0),
        }
    }

    /// The farthest whole-metre cell from (136, 136) that moved more than
    /// `floor` metres between `before` and `after`, in metres.
    fn reach(before: &Heightmap, after: &Heightmap, floor: f32) -> f32 {
        let mut farthest = 0.0_f32;
        for x in 120..=152 {
            for y in 120..=152 {
                if (after.get(x, y) - before.get(x, y)).abs() > floor {
                    let dx = super::metre(x) - 136.0;
                    let dy = super::metre(y) - 136.0;
                    farthest = farthest.max(dx.hypot(dy));
                }
            }
        }
        farthest
    }

    /// Asserts two heights agree to within a millimetre.
    #[track_caller]
    fn assert_close(got: f32, want: f32, what: &str) {
        assert!(
            (got - want).abs() < 0.001,
            "{what}: got {got}, wanted {want}"
        );
    }

    /// A raise is a cosine sphere: the strength at the centre, nothing at or
    /// past the radius, and one patch moved.
    #[test]
    fn a_raise_is_a_cosine_sphere() -> Result<(), &'static str> {
        let before = flat();
        let mut ground = before.clone();
        let moved = stroke(
            &mut ground,
            &before,
            &point(LandBrushAction::Raise, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the stroke was allowed")?;
        assert_eq!(moved.into_iter().collect::<Vec<_>>(), vec![(8, 8)]);
        assert_close(ground.get(136, 136), 21.0, "the centre");
        assert_close(ground.get(140, 136), 20.0, "the radius");
        assert_close(
            ground.get(138, 136),
            20.0 + core::f32::consts::FRAC_1_SQRT_2,
            "half way",
        );
        assert!(
            reach(&before, &ground, 0.0) < 4.0,
            "nothing moves at the radius"
        );
        Ok(())
    }

    /// A lower takes the strength away at the centre.
    #[test]
    fn a_lower_takes_the_strength_away() -> Result<(), &'static str> {
        let before = flat();
        let mut ground = before.clone();
        let _moved = stroke(
            &mut ground,
            &before,
            &point(LandBrushAction::Lower, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the stroke was allowed")?;
        assert_close(ground.get(136, 136), 19.0, "the centre");
        Ok(())
    }

    /// A flatten of strength one levels the centre to the reference height
    /// and reaches `√2` × the radius.
    #[test]
    fn a_flatten_reaches_root_two_radii() -> Result<(), &'static str> {
        let before = flat();
        let mut ground = before.clone();
        let _moved = stroke(
            &mut ground,
            &before,
            &point(LandBrushAction::Level, 1.0, 21.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the stroke was allowed")?;
        assert_close(ground.get(136, 136), 21.0, "the centre");
        let farthest = reach(&before, &ground, 0.0);
        assert!(
            farthest > 4.5 && farthest <= 4.0 * core::f32::consts::SQRT_2,
            "the flatten reached {farthest} m"
        );
        Ok(())
    }

    /// A revert returns toward the baked heightmap within `√radius` alone,
    /// so a 4 m revert leaves the far side of a raise standing.
    #[test]
    fn a_revert_reaches_the_root_of_the_radius() -> Result<(), &'static str> {
        let baked = flat();
        let mut ground = baked.clone();
        let _raised = stroke(
            &mut ground,
            &baked,
            &point(LandBrushAction::Raise, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the raise was allowed")?;
        let _reverted = stroke(
            &mut ground,
            &baked,
            &point(LandBrushAction::Revert, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the revert was allowed")?;
        assert_close(ground.get(136, 136), 20.0, "the centre, reverted");
        assert!(
            ground.get(139, 136) > 20.1,
            "3 m out, past √4 m, the raise stands"
        );
        Ok(())
    }

    /// The area form raises the whole rectangle, its corner as much as its
    /// middle.
    #[test]
    fn the_area_form_raises_the_whole_rectangle() -> Result<(), &'static str> {
        let before = flat();
        let mut ground = before.clone();
        let edit = LandEdit {
            area: TerraformArea::new(132.0, 132.0, 140.0, 140.0),
            ..point(LandBrushAction::Raise, 1.0, 0.0)
        };
        let _moved = stroke(&mut ground, &before, &edit, &|_x, _y| true, None)
            .ok_or("the stroke was allowed")?;
        assert_close(ground.get(136, 136), 21.0, "the middle");
        assert_close(ground.get(133, 133), 21.0, "the corner");
        assert_close(ground.get(141, 136), 20.0, "outside");
        Ok(())
    }

    /// The limits hold a stroke within reach of the baked heightmap, both
    /// ways.
    #[test]
    fn the_limits_hold_a_stroke_to_the_baked_ground() -> Result<(), &'static str> {
        let baked = flat();
        let limits = Some(Limits {
            raise: 2.0,
            lower: -2.0,
        });
        let mut raised = baked.clone();
        let _moved = stroke(
            &mut raised,
            &baked,
            &point(LandBrushAction::Raise, 5.0, 0.0),
            &|_x, _y| true,
            limits,
        )
        .ok_or("the raise was allowed")?;
        assert_close(raised.get(136, 136), 22.0, "the raise, held");
        let mut lowered = baked.clone();
        let _moved = stroke(
            &mut lowered,
            &baked,
            &point(LandBrushAction::Lower, 5.0, 0.0),
            &|_x, _y| true,
            limits,
        )
        .ok_or("the lower was allowed")?;
        assert_close(lowered.get(136, 136), 18.0, "the lower, held");
        Ok(())
    }

    /// A stroke whose every cell is refused is no stroke, and moves nothing.
    #[test]
    fn a_refused_stroke_is_nothing() {
        let before = flat();
        let mut ground = before.clone();
        let refused = stroke(
            &mut ground,
            &before,
            &point(LandBrushAction::Raise, 1.0, 0.0),
            &|_x, _y| false,
            None,
        );
        assert!(refused.is_none());
        assert_eq!(ground, before);
    }

    /// A smooth pulls a peak down toward its neighbours, and roughen moves
    /// the ground by OpenSim's noise field.
    #[test]
    fn smooth_and_roughen_move_the_ground() -> Result<(), &'static str> {
        let baked = flat();
        let mut ground = baked.clone();
        let _raised = stroke(
            &mut ground,
            &baked,
            &point(LandBrushAction::Raise, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the raise was allowed")?;
        let peak = ground.get(136, 136);
        let _smoothed = stroke(
            &mut ground,
            &baked,
            &point(LandBrushAction::Smooth, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the smooth was allowed")?;
        assert!(ground.get(136, 136) < peak, "the peak came down");
        let smoothed = ground.clone();
        let _roughened = stroke(
            &mut ground,
            &baked,
            &point(LandBrushAction::Noise, 1.0, 0.0),
            &|_x, _y| true,
            None,
        )
        .ok_or("the roughen was allowed")?;
        assert_close(
            ground.get(136, 136) - smoothed.get(136, 136),
            super::narrow(super::region_noise(136, 136)),
            "the centre moved by the noise at full strength",
        );
        Ok(())
    }

    /// The noise is OpenSim's: values Mono printed for
    /// `TerrainUtil.PerlinNoise2D(x / 256.0, y / 256.0, 8, 1.0)`.
    #[test]
    fn the_noise_is_opensims() {
        for (x, y, want) in NOISE_FROM_MONO {
            let got = super::region_noise(x, y);
            assert!(
                (got - want).abs() < 1e-9,
                "noise at ({x}, {y}): got {got}, Mono printed {want}"
            );
        }
    }

    /// `(x, y, PerlinNoise2D(x / 256.0, y / 256.0, 8, 1.0))`, as Mono 6.14 ran
    /// OpenSim's `TerrainUtil`, copied verbatim (2026-12-11).
    const NOISE_FROM_MONO: [(usize, usize, f64); 8] = [
        (0, 0, 1.521_901_987_493_038_2),
        (136, 136, 0.756_119_080_340_795_3),
        (133, 139, 0.394_286_334_205_361_3),
        (255, 1, 0.945_543_608_118_526_9),
        (17, 200, -0.403_776_949_113_989_76),
        (128, 64, 0.990_180_431_865_155_7),
        (250, 250, 0.377_106_256_706_724_7),
        (1, 255, 0.837_680_885_194_544_1),
    ];
}
