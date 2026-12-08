//! A region with one small parcel that keeps strangers out: the stand-in for
//! the closed aditi parcel `parcel-ban-line` walks into
//! (`book/src/gridspec/land.md` § At the parcel's edge).
//!
//! The aditi parcel was 64 m², somebody else's, and flagged for its allow
//! list and its group; this one is the same size, east of the region's
//! middle, inside an open parcel covering the rest of the region. Both are
//! the caller's owner's, so an avatar the caller does not name is a stranger
//! to both.

use sl_proto::{ParcelFlags, RegionLocalParcelId};
use sl_types::key::{AgentKey, GroupKey, Key, OwnerKey, ParcelKey};

use super::RegionFixture;
use crate::land_shapes::{recount, set_block};
use crate::world::{SceneFixtures, region_wide_parcel};

/// The open parcel's name.
pub const OPEN_PARCEL_NAME: &str = "Fake Grid Open Land";

/// The closed parcel's name.
pub const CLOSED_PARCEL_NAME: &str = "Fake Grid Closed Land";

/// The open parcel's region-local id.
pub const OPEN_PARCEL_LOCAL_ID: RegionLocalParcelId = RegionLocalParcelId(1);

/// The closed parcel's region-local id.
pub const CLOSED_PARCEL_LOCAL_ID: RegionLocalParcelId = RegionLocalParcelId(2);

/// The grid-wide id of the open parcel.
pub const OPEN_PARCEL_ID: ParcelKey = ParcelKey(Key(uuid::Uuid::from_u128(0x0C10_5ED0_0001)));

/// The grid-wide id of the closed parcel.
pub const CLOSED_PARCEL_ID: ParcelKey = ParcelKey(Key(uuid::Uuid::from_u128(0x0C10_5ED0_0002)));

/// The closed parcel's cells: the first column, one past the last, the
/// first row and one past the last — 176 to 184 m east, 124 to 132 m north,
/// 48 m east of the region's middle.
pub const CLOSED_PARCEL_CELLS: (usize, usize, usize, usize) = (44, 46, 31, 33);

/// The region as a [`RegionFixture`]: the closed parcel, owned by `owner`
/// and flagged for its allow list — and for `group` beside it where one is
/// given — with nobody on the list; and the open parcel round it, owned by
/// `owner` too. No objects.
#[must_use]
pub fn closed_parcel(owner: AgentKey, group: Option<GroupKey>) -> RegionFixture {
    let (west, east, south, north) = CLOSED_PARCEL_CELLS;
    let mut open = region_wide_parcel(
        OPEN_PARCEL_LOCAL_ID,
        OwnerKey::Agent(owner),
        OPEN_PARCEL_NAME,
    );
    let mut closed = region_wide_parcel(
        CLOSED_PARCEL_LOCAL_ID,
        OwnerKey::Agent(owner),
        CLOSED_PARCEL_NAME,
    );
    closed.bitmap.fill(0);
    for row in south..north {
        for column in west..east {
            set_block(&mut open.bitmap, column, row, false);
            set_block(&mut closed.bitmap, column, row, true);
        }
    }
    recount(&mut open);
    recount(&mut closed);
    closed.raw_parcel_flags |= ParcelFlags::USE_ACCESS_LIST.bits();
    if let Some(group) = group {
        closed.group = Some(group);
        closed.raw_parcel_flags |= ParcelFlags::USE_ACCESS_GROUP.bits();
    }
    let mut world = SceneFixtures::new();
    world.add_parcel(open, OPEN_PARCEL_ID, 0.0);
    world.add_parcel(closed, CLOSED_PARCEL_ID, 0.0);
    RegionFixture {
        world,
        ..RegionFixture::new()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::ParcelFlags;
    use sl_types::key::{AgentKey, GroupKey};

    use super::{CLOSED_PARCEL_LOCAL_ID, OPEN_PARCEL_LOCAL_ID, closed_parcel};

    /// The closed parcel is 64 m² east of the middle, closed by its list and
    /// its group, and the open one is everything else.
    #[test]
    fn the_closed_parcel_is_a_small_closed_square() -> Result<(), String> {
        let owner = AgentKey::from(uuid::Uuid::from_u128(5));
        let group = GroupKey::from(uuid::Uuid::from_u128(7));
        let fixture = closed_parcel(owner, Some(group));
        let world = &fixture.world;
        let closed = world
            .parcel_by_local_id(CLOSED_PARCEL_LOCAL_ID)
            .ok_or("no closed parcel")?;
        assert_eq!(closed.area.0, 64);
        assert!(closed.flags().contains(ParcelFlags::USE_ACCESS_LIST));
        assert!(closed.flags().contains(ParcelFlags::USE_ACCESS_GROUP));
        assert_eq!(closed.group, Some(group));
        assert_eq!(
            world.parcel_at(180.0, 128.0).map(|parcel| parcel.local_id),
            Some(CLOSED_PARCEL_LOCAL_ID)
        );
        assert_eq!(
            world.parcel_at(128.0, 128.0).map(|parcel| parcel.local_id),
            Some(OPEN_PARCEL_LOCAL_ID)
        );
        assert_eq!(
            world.parcel_at(185.0, 128.0).map(|parcel| parcel.local_id),
            Some(OPEN_PARCEL_LOCAL_ID)
        );
        Ok(())
    }
}
