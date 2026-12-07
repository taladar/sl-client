//! The sandbox: one region-wide parcel a group holds, listed in search, not
//! for sale, selling passes — the stand-in for the aditi sandbox the
//! `land-transactions` census is taken to on Second Life
//! (`book/src/gridspec/land.md` § Transactions).
//!
//! Nobody who logs in holds it, which is the point: the census measures what
//! a resident is refused on somebody else's land, and the pass a group's
//! parcel sells off its price alone, with the pass list off.

use sl_proto::{ParcelFlags, RegionLocalParcelId};
use sl_types::key::{GroupKey, Key, OwnerKey, ParcelKey};
use sl_types::money::LindenAmount;

use super::RegionFixture;
use crate::world::{SceneFixtures, region_wide_parcel};

/// The sandbox parcel's name.
pub const SANDBOX_PARCEL_NAME: &str = "Fake Grid Sandbox";

/// The sandbox parcel's region-local id.
pub const SANDBOX_PARCEL_LOCAL_ID: RegionLocalParcelId = RegionLocalParcelId(1);

/// The grid-wide id of the sandbox parcel.
pub const SANDBOX_PARCEL_ID: ParcelKey = ParcelKey(Key(uuid::Uuid::from_u128(0x005A_4DB0_0001)));

/// What a pass to the sandbox costs, in L$: the aditi sandbox's price.
pub const SANDBOX_PASS_PRICE: u64 = 10;

/// How many hours a pass to the sandbox lasts: the aditi sandbox's.
pub const SANDBOX_PASS_HOURS: f32 = 10.0;

/// The sandbox as a [`RegionFixture`]: one region-wide parcel owned by
/// `group`, its group `group`, listed in search, not for sale, a pass
/// L$ [`SANDBOX_PASS_PRICE`] for [`SANDBOX_PASS_HOURS`] h with the pass list
/// off, and no objects.
///
/// The group is the caller's, since a grid's groups are registered with its
/// builder and a fixture cannot found one.
#[must_use]
pub fn sandbox(group: GroupKey) -> RegionFixture {
    let mut parcel = region_wide_parcel(
        SANDBOX_PARCEL_LOCAL_ID,
        OwnerKey::Group(group),
        SANDBOX_PARCEL_NAME,
    );
    parcel.group = Some(group);
    parcel.raw_parcel_flags |= ParcelFlags::SHOW_DIRECTORY.bits();
    parcel.pass_price = LindenAmount(SANDBOX_PASS_PRICE);
    parcel.pass_hours = SANDBOX_PASS_HOURS;
    let mut world = SceneFixtures::new();
    world.add_parcel(parcel, SANDBOX_PARCEL_ID, 0.0);
    RegionFixture {
        world,
        ..RegionFixture::new()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::ParcelFlags;
    use sl_types::key::{GroupKey, OwnerKey};

    use super::{SANDBOX_PARCEL_LOCAL_ID, sandbox};

    /// The sandbox is the group's, in search, not for sale, and sells passes
    /// with the pass list off.
    #[test]
    fn the_sandbox_is_a_groups_parcel_selling_passes() -> Result<(), String> {
        let group = GroupKey::from(uuid::Uuid::from_u128(7));
        let fixture = sandbox(group);
        let parcel = fixture
            .world
            .parcel_by_local_id(SANDBOX_PARCEL_LOCAL_ID)
            .ok_or("the sandbox has no parcel")?;
        assert_eq!(parcel.owner, OwnerKey::Group(group));
        assert_eq!(parcel.group, Some(group));
        let flags = parcel.flags();
        assert!(flags.contains(ParcelFlags::SHOW_DIRECTORY));
        assert!(!flags.contains(ParcelFlags::FOR_SALE));
        assert!(!flags.contains(ParcelFlags::USE_PASS_LIST));
        assert_eq!(parcel.pass_price.0, 10);
        Ok(())
    }
}
