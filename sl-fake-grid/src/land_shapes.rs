//! Reshaping a region's land: cutting a parcel in two and joining parcels
//! into one.
//!
//! Two callers make the same change. A viewer asks with `ParcelDivide` and
//! `ParcelJoin` ([`crate::parcel_edits`]), and a script with
//! `osParcelSubdivide` and `osParcelJoin` (`scripts::land_writers`). Each
//! decides whether the change may be made and whom to tell, and both leave the
//! bitmap surgery to this module, which does it the way OpenSim's land module
//! does (`LandManagementModule.Subdivide` and `Join`).

use sl_proto::{LandArea, LandingType, ParcelInfo, RegionLocalParcelId};
use sl_types::map::{Direction, RegionCoordinates};

use crate::world::{ParcelListing, SceneFixtures};

/// The blocks along each edge of a region's parcel bitmap.
pub(crate) const BLOCKS: usize = 64;

/// The edge of one parcel block, in metres.
pub(crate) const BLOCK_METRES: f32 = 4.0;

/// `ParcelFlags.ShowDirectory`, which a cut-off parcel loses.
const PARCEL_FLAG_SHOW_DIRECTORY: u32 = 0x400;

/// A rectangle of whole parcel blocks, `west..east` by `south..north`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Blocks {
    /// The first block column.
    pub(crate) west: usize,
    /// The first block row.
    pub(crate) south: usize,
    /// One past the last block column.
    pub(crate) east: usize,
    /// One past the last block row.
    pub(crate) north: usize,
}

impl Blocks {
    /// The blocks a metre rectangle covers, as OpenSim's
    /// `ModifyLandBitmapSquare` reads one: each edge divided down to a block,
    /// so a block is in only if the rectangle reaches its far edge.
    pub(crate) fn of_metres(west: i32, south: i32, east: i32, north: i32) -> Self {
        let block = |metre: i32| {
            usize::try_from(metre.div_euclid(4))
                .unwrap_or(0)
                .min(BLOCKS)
        };
        Self {
            west: block(west),
            south: block(south),
            east: block(east),
            north: block(north),
        }
    }

    /// Every block of the rectangle, row by row.
    fn each(self) -> impl Iterator<Item = (usize, usize)> {
        (self.south..self.north)
            .flat_map(move |block_y| (self.west..self.east).map(move |block_x| (block_x, block_y)))
    }
}

/// Cuts `blocks` off the parcel `local_id` as a new parcel: a copy of it with
/// the next local id, a new key, no dwell, no search listing and no landing
/// point. A landing point the parcel no longer covers goes too.
///
/// Returns the new parcel and what is left of the old one, or [`None`] when
/// there is no parcel `local_id`. The caller has checked that the blocks are
/// all the parcel's.
pub(crate) fn subdivide(
    world: &mut SceneFixtures,
    local_id: RegionLocalParcelId,
    blocks: Blocks,
) -> Option<(ParcelInfo, ParcelInfo)> {
    let original = world.parcel_by_local_id(local_id)?.clone();
    let next = world
        .parcels
        .iter()
        .map(|parcel| parcel.local_id.0)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut cut = original;
    cut.local_id = RegionLocalParcelId(next);
    cut.bitmap = vec![0; BLOCKS * BLOCKS / 8];
    for (block_x, block_y) in blocks.each() {
        set_block(&mut cut.bitmap, block_x, block_y, true);
    }
    cut.raw_parcel_flags &= !PARCEL_FLAG_SHOW_DIRECTORY;
    cut.landing_type = LandingType::Anywhere;
    cut.user_location = RegionCoordinates::new(0.0, 0.0, 0.0);
    cut.user_look_at = Direction::new(0.0, 0.0, 0.0);
    recount(&mut cut);
    let parcel = world.parcel_mut(local_id)?;
    for (block_x, block_y) in blocks.each() {
        set_block(&mut parcel.bitmap, block_x, block_y, false);
    }
    recount(parcel);
    if parcel.landing_type == LandingType::LandingPoint {
        let (x, y) = (
            parcel.user_location.x().trunc(),
            parcel.user_location.y().trunc(),
        );
        if !parcel.contains_point(x, y) {
            parcel.landing_type = LandingType::Anywhere;
            parcel.user_location = RegionCoordinates::new(0.0, 0.0, 0.0);
            parcel.user_look_at = Direction::new(0.0, 0.0, 0.0);
        }
    }
    let original = parcel.clone();
    let key = sl_proto::ParcelKey::from(world.script_instances.mint_id());
    world.listings.push(ParcelListing {
        local_id: cut.local_id,
        parcel_id: key,
        dwell: 0.0,
    });
    world.parcels.push(cut.clone());
    Some((cut, original))
}

/// Joins the parcels `others` into `master`, which takes their blocks and
/// their dwell; they are gone afterwards.
///
/// Returns the joined parcel, or [`None`] when there is no parcel `master`.
/// An id in `others` that names no parcel is passed over.
pub(crate) fn join(
    world: &mut SceneFixtures,
    master: RegionLocalParcelId,
    others: &[RegionLocalParcelId],
) -> Option<ParcelInfo> {
    world.parcel_by_local_id(master)?;
    let mut blocks = Vec::new();
    let mut dwell = 0.0;
    for other in others {
        let Some(index) = world
            .parcels
            .iter()
            .position(|parcel| parcel.local_id == *other)
        else {
            continue;
        };
        let absorbed = world.parcels.remove(index);
        blocks.push(absorbed.bitmap);
        if let Some(listing) = world
            .listings
            .iter()
            .position(|listing| listing.local_id == *other)
        {
            dwell += world.listings.remove(listing).dwell;
        }
    }
    if let Some(listing) = world
        .listings
        .iter_mut()
        .find(|listing| listing.local_id == master)
    {
        listing.dwell += dwell;
    }
    let parcel = world.parcel_mut(master)?;
    for bitmap in blocks {
        for (into, from) in parcel.bitmap.iter_mut().zip(bitmap) {
            *into |= from;
        }
    }
    recount(parcel);
    Some(parcel.clone())
}

/// Sets or clears the block `(x, y)` of a parcel bitmap.
pub(crate) fn set_block(bitmap: &mut [u8], x: usize, y: usize, on: bool) {
    let bit = y.saturating_mul(BLOCKS).saturating_add(x);
    if let Some(byte) = bitmap.get_mut(bit / 8) {
        let mask = 1_u8 << (bit % 8);
        if on {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }
}

/// Recounts a parcel's area and bounding box from its bitmap, as OpenSim's
/// `ForceUpdateLandInfo` does: a parcel holding no block has no area and a
/// box at the origin.
pub(crate) fn recount(parcel: &mut ParcelInfo) {
    let mut blocks = 0_u32;
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for y in 0..BLOCKS {
        for x in 0..BLOCKS {
            let bit = y.saturating_mul(BLOCKS).saturating_add(x);
            let set = parcel
                .bitmap
                .get(bit / 8)
                .is_some_and(|byte| byte & (1 << (bit % 8)) != 0);
            if !set {
                continue;
            }
            blocks = blocks.saturating_add(1);
            bounds = Some(bounds.map_or((x, y, x, y), |(west, south, east, north)| {
                (west.min(x), south.min(y), east.max(x), north.max(y))
            }));
        }
    }
    let edge = |block: usize| f32::from(u16::try_from(block).unwrap_or(u16::MAX)) * BLOCK_METRES;
    let (west, south, east, north) = bounds.map_or((0.0, 0.0, 0.0, 0.0), |(w, s, e, n)| {
        (
            edge(w),
            edge(s),
            edge(e.saturating_add(1)),
            edge(n.saturating_add(1)),
        )
    });
    parcel.aabb_min = RegionCoordinates::new(west, south, 0.0);
    parcel.aabb_max = RegionCoordinates::new(east, north, 0.0);
    parcel.area = LandArea(blocks.saturating_mul(16));
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{AgentKey, LandArea, OwnerKey, RegionLocalParcelId};
    use sl_types::map::RegionCoordinates;

    use super::{Blocks, join, recount, set_block, subdivide};
    use crate::world::{SceneFixtures, region_wide_parcel};

    /// A whole region's area, 256 m by 256 m.
    const REGION_AREA: u32 = 256 * 256;

    /// A cut and a join recount the area and the box from the bitmap.
    #[test]
    fn a_recount_reads_the_blocks_the_bitmap_holds() {
        let mut parcel = crate::world::rect_parcel(
            RegionLocalParcelId(1),
            OwnerKey::Agent(AgentKey::from(uuid::Uuid::nil())),
            "box",
            8.0,
            4.0,
            16.0,
            12.0,
        );
        set_block(&mut parcel.bitmap, 2, 1, false);
        recount(&mut parcel);
        assert_eq!(parcel.area, LandArea(3 * 16));
        assert_eq!(parcel.aabb_min, RegionCoordinates::new(8.0, 4.0, 0.0));
        assert_eq!(parcel.aabb_max, RegionCoordinates::new(16.0, 12.0, 0.0));
    }

    /// A metre edge short of a block's far side leaves that block out.
    #[test]
    fn a_rectangle_covers_the_blocks_it_reaches_across() {
        assert_eq!(
            Blocks::of_metres(0, 4, 7, 256),
            Blocks {
                west: 0,
                south: 1,
                east: 1,
                north: 64
            }
        );
    }

    /// A cut takes the next local id and the blocks; the join gives them back
    /// to the parcel it was cut from, which keeps its own id.
    #[test]
    fn a_cut_and_its_join_leave_the_region_as_it_was() -> Result<(), &'static str> {
        let mut world = SceneFixtures::new();
        world.parcels.push(region_wide_parcel(
            RegionLocalParcelId(1),
            OwnerKey::Agent(AgentKey::from(uuid::Uuid::nil())),
            "Land",
        ));
        let (cut, rest) = subdivide(
            &mut world,
            RegionLocalParcelId(1),
            Blocks::of_metres(0, 0, 64, 64),
        )
        .ok_or("the parcel is gone")?;
        assert_eq!(cut.local_id, RegionLocalParcelId(2));
        assert_eq!(cut.area, LandArea(4096));
        assert_eq!(rest.area, LandArea(REGION_AREA - 4096));
        assert_eq!(
            world.parcel_at(10.0, 10.0).map(|parcel| parcel.local_id),
            Some(RegionLocalParcelId(2))
        );
        let joined = join(&mut world, RegionLocalParcelId(1), &[cut.local_id])
            .ok_or("the parcel is gone")?;
        assert_eq!(joined.area, LandArea(REGION_AREA));
        assert_eq!(world.parcels.len(), 1);
        Ok(())
    }

    /// After a cut, a location on it resolves to the cut's key and one beside
    /// it to the parcel it was cut from, whose bounding box still spans the
    /// cut: the covers follow the bitmaps, not the boxes.
    #[test]
    fn a_cut_is_covered_by_its_own_key() -> Result<(), &'static str> {
        let mut world = SceneFixtures::new();
        let whole = sl_proto::ParcelKey::from(uuid::Uuid::from_u128(1));
        world.add_parcel(
            region_wide_parcel(
                RegionLocalParcelId(1),
                OwnerKey::Agent(AgentKey::from(uuid::Uuid::nil())),
                "Land",
            ),
            whole,
            0.0,
        );
        let (cut, _rest) = subdivide(
            &mut world,
            RegionLocalParcelId(1),
            Blocks::of_metres(0, 0, 32, 32),
        )
        .ok_or("the parcel is gone")?;
        let cut_key = world
            .listing_by_local_id(cut.local_id)
            .ok_or("the cut has no listing")?
            .parcel_id;
        let covers = world.parcel_covers();
        let at = |x: f32, y: f32| {
            covers
                .iter()
                .find(|cover| {
                    cover.west <= x && x < cover.east && cover.south <= y && y < cover.north
                })
                .map(|cover| cover.parcel_id)
        };
        assert_eq!(at(16.0, 16.0), Some(cut_key));
        assert_eq!(at(40.0, 16.0), Some(whole));
        assert_eq!(at(16.0, 40.0), Some(whole));
        assert_eq!(at(255.0, 255.0), Some(whole));
        Ok(())
    }
}
