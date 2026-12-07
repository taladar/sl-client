//! The rest of the grid: a population for search to find that the fake grid
//! simulates nothing of ([`DirectoryListings`]).
//!
//! A grid with a search index answers a common word with page after page of
//! residents, groups and places, and that is what a viewer's *Search* floater
//! has to page through, sort and filter. A handful of test accounts and one
//! region's parcels cannot show any of it, so the conformance grid lists this
//! population beside them. Its shape is what the `search-directory` census
//! measured Second Life answering (`book/src/gridspec/search.md`):
//!
//! - more than two pages of residents and of groups for "linden";
//! - more than two pages of places for it, more than a page of them General,
//!   more than a page uncategorised, and more than a page in the Linden
//!   category that a browse of the Linden locations lists; their traffic
//!   mixes the ratings and categories in every page;
//! - fewer than a page of parcels for sale, some of them General, each in a
//!   land product the product list names;
//! - one classified, and no events.
//!
//! Every id is fixed, so two runs list the same rows.

use sl_proto::{ClassifiedCategory, ClassifiedInfo, Maturity, ParcelCategory};
use sl_types::key::{AgentKey, ClassifiedKey, GroupKey, Key, OwnerKey, ParcelKey};
use sl_types::map::{GlobalCoordinates, LandArea, RegionName};
use sl_types::money::LindenAmount;
use uuid::Uuid;

use crate::directory::{
    DirectoryListings, ListedGroup, ListedParcel, ListedRegion, ListedResident,
};

/// How many residents and groups are listed.
const LISTED: u32 = 250;

/// The parcels of each listed region: sixteen columns of eight rows, each
/// parcel 16 by 32 metres.
const PARCELS_PER_REGION: u32 = 120;

/// The first id of each kind of listed thing; the n-th is this plus n.
const RESIDENT_IDS: u128 = 0x00D1_5EC7_0001_0000_0000;
/// See [`RESIDENT_IDS`].
const GROUP_IDS: u128 = 0x00D1_5EC7_0002_0000_0000;
/// See [`RESIDENT_IDS`].
const PARCEL_IDS: u128 = 0x00D1_5EC7_0003_0000_0000;
/// See [`RESIDENT_IDS`].
const CLASSIFIED_IDS: u128 = 0x00D1_5EC7_0004_0000_0000;

/// The listed regions: name, grid column, rating and land product. Far from
/// any region a scene places, so none is anyone's neighbour.
const REGIONS: [(&str, u32, Maturity, &str); 4] = [
    ("Linden Shores", 3000, Maturity::Pg, "023"),
    ("Linden Meadows", 3001, Maturity::Pg, "023"),
    ("Linden Heights", 3002, Maturity::Mature, "023"),
    ("Linden Wilds", 3003, Maturity::Adult, "024"),
];

/// The grid row of every listed region.
const REGIONS_ROW: u32 = 3000;

/// The id `base` plus `n`.
fn listed_id(base: u128, n: u32) -> Uuid {
    Uuid::from_u128(base.wrapping_add(u128::from(n)))
}

/// The resident listed `n`-th.
fn resident(n: u32) -> ListedResident {
    ListedResident {
        agent_id: AgentKey(Key(listed_id(RESIDENT_IDS, n))),
        first_name: format!("Listed{n:03}"),
        last_name: "Linden".to_owned(),
    }
}

/// The group listed `n`-th: every fifth one mature.
fn group(n: u32) -> ListedGroup {
    ListedGroup {
        group_id: GroupKey(Key(listed_id(GROUP_IDS, n))),
        name: format!("Linden Society {n:03}"),
        members: i32::try_from(n % 7).unwrap_or(0).saturating_add(1),
        mature: n.is_multiple_of(5),
    }
}

/// The category of the parcel `n` of its region: a third uncategorised, a
/// third in the Linden category, a third residential.
const fn category(n: u32) -> ParcelCategory {
    match n % 3 {
        0 => ParcelCategory::None,
        1 => ParcelCategory::Linden,
        _ => ParcelCategory::Residential,
    }
}

/// The parcel `n` of the region listed `region`-th.
fn parcel(region: u32, n: u32) -> ListedParcel {
    let index = region.saturating_mul(PARCELS_PER_REGION).saturating_add(n);
    let column = n % 16;
    let row = n / 16;
    ListedParcel {
        parcel_id: ParcelKey(Key(listed_id(PARCEL_IDS, index))),
        name: format!("Linden Plot {index:03}"),
        description: "A listed parcel of the rest of the grid.".to_owned(),
        owner: OwnerKey::Agent(resident(index % LISTED).agent_id),
        corner: (
            f32::from(u16::try_from(column.saturating_mul(16)).unwrap_or(0)),
            f32::from(u16::try_from(row.saturating_mul(32)).unwrap_or(0)),
        ),
        height: 22.0,
        area: LandArea(512),
        category: category(n),
        // Traffic that walks every rating and category through every page.
        dwell: f32::from(u16::try_from(index.wrapping_mul(37) % 500).unwrap_or(0)),
        sale_price: (index % 9 == 4)
            .then(|| LindenAmount(1_000_u64.saturating_add(u64::from(index).saturating_mul(25)))),
        auction: false,
        snapshot_id: None,
    }
}

/// The one classified: General, in the first listed region.
fn classified() -> ClassifiedInfo {
    let parcel = parcel(0, 0);
    ClassifiedInfo {
        classified_id: ClassifiedKey(Key(listed_id(CLASSIFIED_IDS, 0))),
        creator_id: resident(0).agent_id,
        creation_date: 1_790_000_000,
        expiration_date: 1_821_536_000,
        category: ClassifiedCategory::Shopping,
        name: "Linden Plot Market".to_owned(),
        description: "Everything for a listed parcel.".to_owned(),
        parcel_id: parcel.parcel_id,
        parent_estate: 1,
        snapshot_id: None,
        sim_name: RegionName::try_new("Linden Shores").ok(),
        pos_global: GlobalCoordinates::new(
            f64::from(REGIONS[0].1) * 256.0 + 8.0,
            f64::from(REGIONS_ROW) * 256.0 + 16.0,
            22.0,
        ),
        parcel_name: parcel.name,
        classified_flags: 0,
        price_for_listing: LindenAmount(50),
    }
}

/// The population the conformance grid lists as the rest of Second Life.
#[must_use]
pub fn population() -> DirectoryListings {
    let regions = (0_u32..)
        .zip(REGIONS)
        .filter_map(|(index, (name, grid_x, maturity, sku))| {
            Some(ListedRegion {
                name: RegionName::try_new(name).ok()?,
                grid_x,
                grid_y: REGIONS_ROW,
                maturity,
                product_sku: sku.to_owned(),
                parcels: (0..PARCELS_PER_REGION).map(|n| parcel(index, n)).collect(),
            })
        })
        .collect();
    DirectoryListings {
        residents: (0..LISTED).map(resident).collect(),
        groups: (0..LISTED).map(group).collect(),
        regions,
        events: Vec::new(),
        classifieds: vec![classified()],
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{Maturity, ParcelCategory};

    use super::population;

    #[test]
    fn the_population_has_the_measured_shape() {
        let listed = population();
        assert_eq!(listed.regions.len(), 4);
        let parcels: Vec<_> = listed
            .regions
            .iter()
            .flat_map(|region| region.parcels.iter().map(move |parcel| (region, parcel)))
            .collect();
        let count = |keep: &dyn Fn(&(&super::ListedRegion, &super::ListedParcel)) -> bool| {
            parcels.iter().filter(|entry| keep(entry)).count()
        };
        assert!(parcels.len() > 201, "more than two pages of places");
        assert!(count(&|(region, _)| region.maturity == Maturity::Pg) > 101);
        assert!(count(&|(_, parcel)| parcel.category == ParcelCategory::None) > 101);
        assert!(
            count(
                &|(region, parcel)| parcel.category == ParcelCategory::Linden
                    && region.maturity != Maturity::Adult
            ) > 101,
            "a page of General and Moderate Linden locations and one more"
        );
        let for_sale = count(&|(_, parcel)| parcel.sale_price.is_some());
        assert!(for_sale > 1 && for_sale < 100, "fewer than a page for sale");
        let general_for_sale = count(&|(region, parcel)| {
            parcel.sale_price.is_some() && region.maturity == Maturity::Pg
        });
        assert!(general_for_sale > 0 && general_for_sale < for_sale);
        let mut ids: Vec<_> = parcels.iter().map(|(_, parcel)| parcel.parcel_id).collect();
        ids.sort_by_key(|id| id.uuid());
        ids.dedup();
        assert_eq!(ids.len(), parcels.len(), "every parcel id is its own");
        assert_eq!(listed.classifieds.len(), 1);
        assert!(listed.events.is_empty());
    }
}
