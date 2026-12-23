//! Terrain layer kinds and patch headers.

use sl_wire::RegionHandle;

/// The kind of layer carried in a `LayerData` message, identified by the
/// single-byte type code in the layer's group header. LAND is the terrain
/// heightmap (the one a renderer needs for the ground); WIND/CLOUD/WATER carry
/// the per-region wind field, cloud density, and water height respectively, in
/// the same patched-DCT encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum TerrainLayerType {
    /// Terrain heightmap (`'L'`). Each cell is a ground height in metres.
    Land,
    /// Wind field (`'7'`). Carries the per-patch wind velocity components.
    Wind,
    /// Cloud density (`'8'`).
    Cloud,
    /// Water height (`'W'`).
    Water,
    /// Terrain heightmap for a variable-sized ("large"/var) region (`'M'`),
    /// which packs the patch coordinates in 32 bits instead of 10.
    LandExtended,
    /// Wind field for a variable-sized region (`'9'`).
    WindExtended,
    /// Cloud density for a variable-sized region (`':'`).
    CloudExtended,
    /// Water height for a variable-sized region (`'X'`).
    WaterExtended,
    /// An unrecognised layer type code.
    Unknown(u8),
}

impl TerrainLayerType {
    /// Classifies a `LayerData` group-header layer-type code.
    #[must_use]
    pub const fn from_code(code: u8) -> Self {
        match code {
            b'L' => Self::Land,
            b'7' => Self::Wind,
            b'8' => Self::Cloud,
            b'W' => Self::Water,
            b'M' => Self::LandExtended,
            b'9' => Self::WindExtended,
            b':' => Self::CloudExtended,
            b'X' => Self::WaterExtended,
            other => Self::Unknown(other),
        }
    }

    /// The wire layer-type code for this layer.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Land => b'L',
            Self::Wind => b'7',
            Self::Cloud => b'8',
            Self::Water => b'W',
            Self::LandExtended => b'M',
            Self::WindExtended => b'9',
            Self::CloudExtended => b':',
            Self::WaterExtended => b'X',
            Self::Unknown(other) => other,
        }
    }

    /// Whether this is a variable-region ("large") layer, whose patches pack
    /// their coordinates in 32 bits rather than 10.
    #[must_use]
    pub const fn is_extended(self) -> bool {
        matches!(
            self,
            Self::LandExtended | Self::WindExtended | Self::CloudExtended | Self::WaterExtended
        )
    }

    /// Whether this is a terrain (ground-height) layer (`Land`/`LandExtended`).
    #[must_use]
    pub const fn is_land(self) -> bool {
        matches!(self, Self::Land | Self::LandExtended)
    }
}

/// One decoded terrain patch: a `size`×`size` block of values (row-major, the
/// row index running along the region's Y axis) at patch grid position
/// (`patch_x`, `patch_y`) within its region. A standard region is 16×16 patches
/// of 16×16 cells (256×256 metres); cell (`x`, `y`) within the patch maps to
/// region cell (`patch_x*size + x`, `patch_y*size + y`). For a [`Land`] patch
/// the values are ground heights in metres.
///
/// [`Land`]: TerrainLayerType::Land
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerrainPatch {
    /// The region this patch belongs to (its [`RegionHandle`]), or `0` if not yet
    /// known for the originating simulator.
    pub region_handle: RegionHandle,
    /// The layer this patch belongs to.
    pub layer: TerrainLayerType,
    /// The patch column (grid X) within the region.
    pub patch_x: u32,
    /// The patch row (grid Y) within the region.
    pub patch_y: u32,
    /// The patch edge length in cells (16 for a standard region, 32 for a
    /// variable-region "large" patch).
    pub size: u32,
    /// The decoded values, row-major (`row * size + col`), length `size*size`.
    /// For a terrain layer these are ground heights in metres.
    pub values: Vec<f32>,
}

impl TerrainPatch {
    /// The value at cell (`x`, `y`) within the patch (`x`/`y` in `0..size`), or
    /// `None` if out of range. For a terrain layer this is a height in metres.
    #[must_use]
    pub fn value(&self, x: u32, y: u32) -> Option<f32> {
        if x >= self.size || y >= self.size {
            return None;
        }
        let index = usize::try_from(y.wrapping_mul(self.size).wrapping_add(x)).ok()?;
        self.values.get(index).copied()
    }
}

/// The cells along each side of a region's wind grid. The wind is one 16×16
/// grid over the whole region, whatever the region's size (the reference's
/// `LLWind::mSize`).
const WIND_GRID_SIZE: usize = 16;

/// The factor the reference scales every wind value it reads by
/// (`WIND_SCALE_HACK`, "to make wind speeds more realistic").
const WIND_SCALE: f32 = 2.0;

/// [`WIND_GRID_SIZE`] as the cell count a coordinate is scaled by.
const WIND_GRID_CELLS: f32 = 16.0;

/// [`WIND_GRID_SIZE`] as the bound of the cells a coordinate may fall in.
const WIND_GRID_CELLS_U8: u8 = 16;

/// A region's wind field: the two components of one `LayerData` wind message,
/// a 16×16 grid each, spread evenly over the region.
///
/// Both grids send the wind as one message of two patches, both at patch
/// position (0, 0): the east-west component first, then the north-south one
/// (`LLWind::decompress`, OpenSim's `SendWindData`). Since the two patches
/// share a position, only their order tells them apart, which is why the
/// session pairs them into this rather than leaving a consumer to pair two
/// [`TerrainPatch`]es.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RegionWind {
    /// The region this wind blows in, or `0` if not yet known for the
    /// originating simulator.
    pub region_handle: RegionHandle,
    /// The east-west (+X) component in metres per second, as sent (unscaled),
    /// row-major (`row * 16 + col`, the row running along the region's Y
    /// axis).
    pub x: Vec<f32>,
    /// The north-south (+Y) component in metres per second, as sent, in the
    /// same layout as [`x`](Self::x).
    pub y: Vec<f32>,
}

impl RegionWind {
    /// Pair a wind message's two decoded patches into a field, or `None` when
    /// they are not two 16×16 patches (the only shape either grid sends).
    #[must_use]
    pub fn from_patches(region_handle: RegionHandle, patches: &[TerrainPatch]) -> Option<Self> {
        let cells = WIND_GRID_SIZE.checked_mul(WIND_GRID_SIZE)?;
        let [east, north] = patches else {
            return None;
        };
        if east.values.len() != cells || north.values.len() != cells {
            return None;
        }
        Some(Self {
            region_handle,
            x: east.values.clone(),
            y: north.values.clone(),
        })
    }

    /// The wind's (east, north) velocity in metres per second at the
    /// region-local position (`pos_x`, `pos_y`) of a region `region_width`
    /// metres across, as the reference's `LLWind::getVelocity` reads it.
    ///
    /// That means its quirks too: the two cells around a position are blended
    /// bilinearly, except in the last row and column, which read their own
    /// cell alone; a negative coordinate reads as zero and one past the far
    /// edge wraps; and every value is doubled.
    #[must_use]
    pub fn velocity(&self, pos_x: f32, pos_y: f32, region_width: f32) -> (f32, f32) {
        let (column, dx) = grid_cell(pos_x, region_width);
        let (row, dy) = grid_cell(pos_y, region_width);
        let last = WIND_GRID_SIZE.saturating_sub(1);
        let at = |grid: &[f32], column: usize, row: usize| {
            row.checked_mul(WIND_GRID_SIZE)
                .and_then(|base| base.checked_add(column))
                .and_then(|index| grid.get(index))
                .copied()
                .unwrap_or(0.0)
        };
        let sample = |grid: &[f32]| {
            if column < last && row < last {
                let right = column.saturating_add(1);
                let up = row.saturating_add(1);
                at(grid, column, row) * (1.0 - dx) * (1.0 - dy)
                    + at(grid, right, row) * dx * (1.0 - dy)
                    + at(grid, column, up) * dy * (1.0 - dx)
                    + at(grid, right, up) * dx * dy
            } else {
                at(grid, column, row)
            }
        };
        (sample(&self.x) * WIND_SCALE, sample(&self.y) * WIND_SCALE)
    }

    /// The region's average (east, north) wind in metres per second, scaled
    /// as [`velocity`](Self::velocity) is (`LLWind::getAverage`).
    #[must_use]
    pub fn average(&self) -> (f32, f32) {
        let mean = |grid: &[f32]| {
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            for value in grid {
                sum += value;
                count += 1.0;
            }
            if count > 0.0 { sum / count } else { 0.0 }
        };
        (mean(&self.x) * WIND_SCALE, mean(&self.y) * WIND_SCALE)
    }
}

/// The wind-grid cell a region-local coordinate falls in and how far across
/// it the coordinate lies (`0.0..1.0`), clamped as `LLWind::getVelocity`
/// clamps: below zero reads as zero, at or past the far edge wraps.
fn grid_cell(coordinate: f32, region_width: f32) -> (usize, f32) {
    let width = if region_width > 0.0 {
        region_width
    } else {
        256.0
    };
    let clamped = if coordinate < 0.0 || coordinate.is_nan() {
        0.0
    } else if coordinate >= width {
        coordinate % width
    } else {
        coordinate
    };
    let scaled = clamped * WIND_GRID_CELLS / width;
    // The largest cell whose start is not past the position: a floor that
    // needs no float-to-integer cast.
    let (column, start) = (0..WIND_GRID_CELLS_U8)
        .rev()
        .map(|cell| (cell, f32::from(cell)))
        .find(|(_, start)| *start <= scaled)
        .unwrap_or((0, 0.0));
    (usize::from(column), scaled - start)
}

/// One `LayerData` message as it came off the wire: what its two headers
/// state and the patches it carried, in the order it carried them.
///
/// [`Event::TerrainPatch`](crate::Event::TerrainPatch) hands a consumer each
/// patch's values; this is everything else the message said — which is what
/// tells two simulators' terrain streams apart: how many patches one message
/// holds, the order a region is walked in, and how each patch was quantized.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerrainLayerBatch {
    /// The region the message is about (its [`RegionHandle`]), or `0` if not
    /// yet known for the originating simulator.
    pub region_handle: RegionHandle,
    /// Whether the message came down a child-agent circuit (a neighbouring
    /// region) rather than the root circuit.
    pub child: bool,
    /// The layer the message's own `LayerID.Type` field names.
    pub message_layer: TerrainLayerType,
    /// The layer the payload's group header names. A simulator writes the
    /// same code in both places; they are kept apart so a census can say so.
    pub layer: TerrainLayerType,
    /// The group header's `stride`.
    pub stride: u32,
    /// The group header's patch edge length, in cells.
    pub patch_size: u32,
    /// The payload's length, in bytes.
    pub payload_len: usize,
    /// The header of each patch, in the order the message carried them.
    pub patches: Vec<TerrainPatchHeader>,
}

/// What one patch's header in a `LayerData` message states.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TerrainPatchHeader {
    /// The patch column (grid X) within the region.
    pub patch_x: u32,
    /// The patch row (grid Y) within the region.
    pub patch_y: u32,
    /// The prequantization exponent: the patch's values were scaled to two to
    /// this power of levels before the transform.
    pub prequant: u32,
    /// The magnitude bits each non-zero coefficient is written in.
    pub word_bits: u32,
    /// The lowest value in the patch.
    pub dc_offset: f32,
    /// The whole number the patch's values span.
    pub range: u32,
}

/// How a layer's patches are written into a `LayerData` payload: the parts of
/// the encoding two simulators that agree on the codec still choose
/// differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LayerEncoding {
    /// The group header's `stride`. A decoder never reads it; a simulator
    /// writes its own.
    pub stride: u32,
    /// The prequantization exponent: a patch's values are scaled to two to
    /// this power of levels before the transform. Between 2 and 17.
    pub prequant: u32,
    /// How a patch with no relief is written.
    pub flat_patches: FlatPatches,
}

impl LayerEncoding {
    /// The reference encoding: a stride of 264, ten bits of prequantization,
    /// every patch transformed.
    pub const REFERENCE: Self = Self {
        stride: 264,
        prequant: 10,
        flat_patches: FlatPatches::Transformed,
    };
}

/// How a patch whose values are all the same is written
/// ([`LayerEncoding::flat_patches`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FlatPatches {
    /// Like any other patch: transformed, its one coefficient written out.
    Transformed,
    /// As a header alone — a `QuantWBits` of zero, the value less a half as
    /// `dc_offset`, a `range` of one and no coefficients — which decodes to
    /// the value exactly. OpenSim's "flat terrain speed up".
    HeaderOnly,
}

/// How many patches go into one `LayerData` message, by the size of what has
/// been written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LayerPacking {
    /// Close a message once what is written has passed this many bytes: the
    /// patch that crosses the line is the message's last.
    CloseOnceOver(usize),
    /// Close a message before the patch that would take it past this many
    /// bytes: no message is longer, but for its end marker.
    KeepWithin(usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// A wind patch whose cell (`column`, `row`) holds `value(column, row)`.
    fn patch(value: impl Fn(u8, u8) -> f32) -> TerrainPatch {
        let mut values = Vec::new();
        for row in 0..16_u8 {
            for column in 0..16_u8 {
                values.push(value(column, row));
            }
        }
        TerrainPatch {
            region_handle: RegionHandle(7),
            layer: TerrainLayerType::Wind,
            patch_x: 0,
            patch_y: 0,
            size: 16,
            values,
        }
    }

    /// A field from an east-west and a north-south patch.
    fn field(east: impl Fn(u8, u8) -> f32, north: impl Fn(u8, u8) -> f32) -> RegionWind {
        RegionWind::from_patches(RegionHandle(7), &[patch(east), patch(north)])
            .unwrap_or_else(|| unreachable!("two 16x16 patches pair"))
    }

    /// Whether two velocities agree to within float rounding.
    fn close(got: (f32, f32), want: (f32, f32)) -> bool {
        (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4
    }

    #[test]
    fn the_first_patch_is_east_west_and_the_second_north_south() {
        let wind = field(|_, _| 1.5, |_, _| -0.25);
        assert_eq!(wind.region_handle, RegionHandle(7));
        // Doubled, as the reference reads every value.
        assert!(close(wind.velocity(100.0, 100.0, 256.0), (3.0, -0.5)));
        assert!(close(wind.average(), (3.0, -0.5)));
    }

    #[test]
    fn only_two_full_patches_pair() {
        assert_eq!(
            RegionWind::from_patches(RegionHandle(1), &[patch(|_, _| 0.0)]),
            None
        );
        let mut short = patch(|_, _| 0.0);
        short.values.truncate(10);
        assert_eq!(
            RegionWind::from_patches(RegionHandle(1), &[patch(|_, _| 0.0), short]),
            None
        );
    }

    #[test]
    fn interior_positions_blend_the_four_cells_around_them() {
        // East wind rising one per column; 16 m cells on a 256 m region.
        let wind = field(|column, _| f32::from(column), |_, row| f32::from(row));
        // Cell (2, 3) starts at (32, 48); a quarter across and half up.
        assert!(close(wind.velocity(36.0, 56.0, 256.0), (4.5, 7.0)));
    }

    #[test]
    fn the_last_row_and_column_read_their_own_cell() {
        let wind = field(|column, _| f32::from(column), |_, row| f32::from(row));
        // Column 15 is not blended towards a 16th that does not exist.
        assert!(close(wind.velocity(250.0, 8.0, 256.0), (30.0, 0.0)));
        assert!(close(wind.velocity(8.0, 250.0, 256.0), (0.0, 30.0)));
    }

    #[test]
    fn out_of_region_positions_clamp_below_and_wrap_above() {
        let wind = field(|column, _| f32::from(column), |_, row| f32::from(row));
        assert!(close(
            wind.velocity(-20.0, -1.0, 256.0),
            wind.velocity(0.0, 0.0, 256.0)
        ));
        assert!(close(
            wind.velocity(256.0 + 36.0, 56.0, 256.0),
            wind.velocity(36.0, 56.0, 256.0)
        ));
    }

    #[test]
    fn a_larger_region_spreads_the_same_grid_wider() {
        let wind = field(|column, _| f32::from(column), |_, _| 0.0);
        // On a 512 m region a cell is 32 m wide.
        assert!(close(wind.velocity(72.0, 0.0, 512.0), (4.5, 0.0)));
    }
}
