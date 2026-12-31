//! Search and the directory: the people, groups, events, places, land,
//! classifieds and land holdings a viewer's *Search* floater and avatar
//! picker ask for, answered from an index of what the grid holds.
//!
//! The index is built when a search arrives, from everything the grid keeps:
//! its accounts, the groups shown in search, the parcels of its regions (a
//! parcel's grid-wide listing gives its id and dwell), the classifieds of the
//! profile store — and [`DirectoryListings`], the **rest of the grid**: the
//! residents, groups, regions, parcels and events a grid-wide search index
//! knows of that this grid simulates nothing of. Second Life's index lists
//! them, and its map shows their regions; OpenSim has no index beyond its
//! account and group services, so it never sees them.
//!
//! What each live grid answers was measured by the `search-directory`
//! conformance case on aditi and the local OpenSim (2026-10-16,
//! `book/src/gridspec/search.md`), and every divergence is a field of
//! [`DirectoryPolicy`]:
//!
//! | | Second Life | OpenSim |
//! | --- | --- | --- |
//! | people ([`PeopleSearch`]) | the index: every word a prefix of the first or last name; a text under three characters not answered; pages of 100 and the marker row; every row offline | `BasicSearchModule` over the account service: an empty text answered empty first; its SQLite store's rule (words under three characters dropped, a first-name **or** last-name prefix); a cut at 101 |
//! | groups ([`GroupSearch`]) | the index: hosted groups shown in search and the listed ones, every word a prefix of a word of the name | the groups service: a name containing the text, shown in search and with members; an empty text answered empty first, then every group |
//! | events, places, land, classifieds, land holdings ([`DirectoryPolicy::index_searches`]) | answered; land and land holdings over the event queue, with each row's land product | not answered |
//! | the UDP avatar picker ([`UdpPicker`]) | one nil row, whatever the name | the account service's matches |
//! | `AvatarPickerSearch` ([`CapPicker`]) | every word anywhere in the username, display name or legacy name; a record with its next-update date | the account service's matches; no next-update date |
//! | the rest of the grid ([`DirectoryPolicy::rest_of_grid`]) | listed and on the map | unknown |
//!
//! Both grids answer a `ParcelInfoRequest` for a parcel of any of their
//! regions, not only the one the asker stands in; Second Life answers one
//! for a listed parcel too.
//!
//! Not measured, and chosen here: the order of a page (Second Life's by name,
//! a places search's by dwell where it asks for that, a land search's by
//! price); what an event search matches; a rating's effect on a group search
//! (a mature group is listed only when a moderate or adult rating is asked
//! for). OpenSim lists its groups in the order the groups service holds them,
//! which here is their ids'.

use std::sync::Arc;

use sl_proto::{
    AvatarPickerResult, ClassifiedCategory, ClassifiedInfo, ClassifiedQueryFlags,
    DirClassifiedResult, DirEventResult, DirFindFlags, DirGroupResult, DirLandResult,
    DirPeopleResult, DirPlaceResult, LandSearchType, Maturity, ParcelCategory, ParcelDetails,
    ParcelListingFlags, PlacesResult, RegionHandle, ServerEvent,
};
use sl_types::key::{AgentKey, GroupKey, OwnerKey, ParcelKey, TextureKey};
use sl_types::map::{GlobalCoordinates, LandArea, RegionName};
use sl_types::money::LindenAmount;
use sl_types::search::EventId;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::driver::SharedSim;
use crate::runtime::GridCore;
use crate::social::warn_on;

/// The rows of one page: the reference viewer's 100 and the one more that says
/// there is a next page.
const PAGE_ROWS: usize = 101;

/// The `STATUS_SEARCH_*_FOUNDNONE` bit: the search matched nothing.
pub const STATUS_FOUND_NONE: u32 = 1 << 2;

/// The `STATUS_SEARCH_*_SHORTSTRING` bit: the text was too short to search
/// for.
pub const STATUS_SHORT_STRING: u32 = 1 << 1;

/// The fewest characters Second Life's index searches a name for.
const MIN_TEXT_CHARS: usize = 3;

/// A classified's mature flag (`CLASSIFIED_FLAG_MATURE`).
const CLASSIFIED_FLAG_MATURE: u8 = 1 << 1;

/// The land product a parcel of each kind of region is listed under, by the
/// Second Life SKUs the land products name (`ProductInfoRequest`): an estate
/// homestead, an estate openspace, and an estate full region for the rest.
const fn region_sku(product: sl_proto::ProductType) -> &'static str {
    match product {
        sl_proto::ProductType::Homestead => "229",
        sl_proto::ProductType::Openspace => "027",
        _ => "024",
    }
}

// ---------------------------------------------------------------------------
// The rest of the grid.
// ---------------------------------------------------------------------------

/// A resident the search index knows who has no account on this grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedResident {
    /// The resident's id.
    pub agent_id: AgentKey,
    /// The legacy first name.
    pub first_name: String,
    /// The legacy last name.
    pub last_name: String,
}

/// A group the search index knows that this grid does not host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedGroup {
    /// The group's id.
    pub group_id: GroupKey,
    /// Its name.
    pub name: String,
    /// How many members it has.
    pub members: i32,
    /// Whether it is listed as mature.
    pub mature: bool,
}

/// A parcel of a [`ListedRegion`].
#[derive(Debug, Clone, PartialEq)]
pub struct ListedParcel {
    /// The parcel's grid-wide id.
    pub parcel_id: ParcelKey,
    /// Its name.
    pub name: String,
    /// Its description.
    pub description: String,
    /// Its owner.
    pub owner: OwnerKey,
    /// Its south-west corner in its region, in metres.
    pub corner: (f32, f32),
    /// The height its listing is anchored at, in metres.
    pub height: f32,
    /// Its area.
    pub area: LandArea,
    /// Its category.
    pub category: ParcelCategory,
    /// Its traffic score.
    pub dwell: f32,
    /// Its price while it is for sale.
    pub sale_price: Option<LindenAmount>,
    /// Whether it is up for auction.
    pub auction: bool,
    /// Its snapshot.
    pub snapshot_id: Option<TextureKey>,
}

/// A region the search index and the world map know that this grid does not
/// simulate, with the parcels listed in it.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedRegion {
    /// Its name.
    pub name: RegionName,
    /// Its grid column.
    pub grid_x: u32,
    /// Its grid row.
    pub grid_y: u32,
    /// Its rating, which is every one of its parcels'.
    pub maturity: Maturity,
    /// The land product its parcels are listed under (`ProductSKU`).
    pub product_sku: String,
    /// Its parcels.
    pub parcels: Vec<ListedParcel>,
}

impl ListedRegion {
    /// The region's handle.
    #[must_use]
    pub const fn handle(&self) -> RegionHandle {
        RegionHandle::from_grid(self.grid_x, self.grid_y)
    }
}

/// An event the search index lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedEvent {
    /// The event's id.
    pub event_id: EventId,
    /// Who runs it.
    pub owner_id: Uuid,
    /// Its name.
    pub name: String,
    /// When it starts, as UNIX seconds.
    pub unix_time: u32,
    /// How long it lasts, in minutes.
    pub duration_minutes: u32,
    /// Its rating.
    pub maturity: Maturity,
}

/// The rest of the grid: what a grid-wide search index knows that this grid
/// holds nothing of ([`FakeGridBuilder::directory`](crate::FakeGridBuilder::directory)).
///
/// [`crate::fixtures::directory`] builds the population the conformance grid
/// is seeded with.
#[expect(
    clippy::module_name_repetitions,
    reason = "read where it is used, `FakeGridBuilder::directory`, where a bare `Listings` \
              would not say what is listed"
)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirectoryListings {
    /// The residents.
    pub residents: Vec<ListedResident>,
    /// The groups.
    pub groups: Vec<ListedGroup>,
    /// The regions and their parcels.
    pub regions: Vec<ListedRegion>,
    /// The events.
    pub events: Vec<ListedEvent>,
    /// The classifieds of residents with no account here.
    pub classifieds: Vec<ClassifiedInfo>,
}

impl DirectoryListings {
    /// The map blocks of the listed regions.
    pub(crate) fn map_blocks(&self) -> Vec<sl_proto::MapRegionInfo> {
        self.regions
            .iter()
            .map(|region| sl_proto::MapRegionInfo {
                name: Some(region.name.clone()),
                grid_coordinates: sl_types::map::GridCoordinates::new(region.grid_x, region.grid_y),
                region_handle: region.handle(),
                maturity: region.maturity,
                region_flags: 0,
                size_x: 256,
                size_y: 256,
                agents: 0,
                water_height: 20,
                map_image_id: TextureKey::from(Uuid::nil()),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// The policy.
// ---------------------------------------------------------------------------

/// How a grid searches its people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleSearch {
    /// Second Life's index: accounts and listed residents, every word of the
    /// text a prefix of the first or the last name, a text under three
    /// characters not answered, pages of 101 rows (100 and a marker).
    Index,
    /// OpenSim's `BasicSearchModule` over its account service: an empty text
    /// answered with an empty reply before the search, the SQLite store's
    /// rule ([`account_matches`]) and its cut at 101.
    AccountService,
}

/// How a grid searches its groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupSearch {
    /// Second Life's index: hosted groups shown in search and listed ones,
    /// every word of the text a prefix of a word of the name, pages of
    /// 101 rows; a text under three characters finds nothing, and is
    /// answered with the one nil row any search that finds nothing is.
    Index,
    /// OpenSim's groups service: groups shown in search with members, whose
    /// name contains the text; an empty text answered with an empty reply
    /// before the search, which then lists every group.
    GroupsService,
}

/// How a grid answers the UDP `AvatarPickerRequest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UdpPicker {
    /// One nil row whatever the name (Second Life: the legacy picker finds
    /// nobody).
    NilRow,
    /// The account service's matches ([`account_matches`]).
    AccountService,
}

/// How a grid answers the `AvatarPickerSearch` capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapPicker {
    /// Every word of the names anywhere in a resident's username, display
    /// name or legacy name; a record with its next-update date and no expiry.
    Index,
    /// The account service's matches ([`account_matches`]); a record with
    /// neither date.
    AccountService,
}

/// How a grid answers search ([`ImitatedGrid::directory_policy`](crate::ImitatedGrid::directory_policy)).
#[expect(
    clippy::module_name_repetitions,
    reason = "read where it is used, `ImitatedGrid::directory_policy`, beside the other \
              policies, where a bare `Policy` would say nothing"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryPolicy {
    /// How people are searched.
    pub people: PeopleSearch,
    /// How groups are searched.
    pub groups: GroupSearch,
    /// Whether events, places, land, classifieds and land holdings are
    /// answered at all — Second Life's index answers them, the land and the
    /// holdings over the event queue; OpenSim answers none.
    pub index_searches: bool,
    /// How the UDP avatar picker is answered.
    pub udp_picker: UdpPicker,
    /// How the picker capability is answered.
    pub cap_picker: CapPicker,
    /// Whether the rest of the grid ([`DirectoryListings`]) is known: listed
    /// in search, its regions on the map, its parcels' listings answered.
    pub rest_of_grid: bool,
}

// ---------------------------------------------------------------------------
// Matching.
// ---------------------------------------------------------------------------

/// The words of a search text, lowercased.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether every one of `wanted` is a prefix of one of the words of
/// `haystack`.
fn every_word_prefixes(wanted: &[String], haystack: &str) -> bool {
    let have = words(haystack);
    wanted.iter().all(|word| {
        have.iter()
            .any(|candidate| candidate.starts_with(word.as_str()))
    })
}

/// Whether `value` matches the SQL `LIKE` `pattern` as SQLite matches one: `%`
/// any run of characters, `_` any one, every other character itself without
/// regard to ASCII case.
fn like(value: &str, pattern: &str) -> bool {
    let value: Vec<char> = value.chars().map(|c| c.to_ascii_lowercase()).collect();
    let pattern: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    like_from(&value, &pattern)
}

/// [`like`] over the remaining characters.
fn like_from(value: &[char], pattern: &[char]) -> bool {
    match pattern.split_first() {
        None => value.is_empty(),
        Some(('%', rest)) => (0..=value.len())
            .any(|skip| value.get(skip..).is_some_and(|tail| like_from(tail, rest))),
        Some((wanted, rest)) => match value.split_first() {
            Some((have, tail)) => (*wanted == '_' || have == wanted) && like_from(tail, rest),
            None => false,
        },
    }
}

/// Whether an account named `first` `last` matches `query` as OpenSim's
/// SQLite account store matches one (`SQLiteUserAccountData.GetUsers`).
///
/// The text is split on single spaces, and a word under three characters is
/// dropped — by a loop that steps past the word moved into the dropped one's
/// place, so of two short words in a row the second stays. No word left, or
/// more than two, matches nobody. One word matches a first **or** last name it
/// begins; two match a first name the first begins **or** a last name the
/// second begins. Lengths are counted as .NET counts them, in UTF-16 units.
#[must_use]
pub fn account_matches(query: &str, first: &str, last: &str) -> bool {
    let mut kept: Vec<&str> = query.trim().split(' ').collect();
    let mut index = 0;
    while index < kept.len() {
        if kept
            .get(index)
            .is_some_and(|word| word.encode_utf16().count() < 3)
        {
            let _dropped = kept.remove(index);
        }
        index = index.saturating_add(1);
    }
    match kept.as_slice() {
        [word] => like(first, &format!("{word}%")) || like(last, &format!("{word}%")),
        [first_word, last_word] => {
            like(first, &format!("{first_word}%")) || like(last, &format!("{last_word}%"))
        }
        _ => false,
    }
}

/// The rows of `rows` from `start`, one page and its marker: Second Life's
/// paging.
fn page<T: Clone>(rows: &[T], start: i32) -> Vec<T> {
    let start = usize::try_from(start).unwrap_or(0);
    rows.iter().skip(start).take(PAGE_ROWS).cloned().collect()
}

/// The rows of `rows` OpenSim's `BasicSearchModule` sends for `start`: from
/// `start` when it falls inside them, at most 101; otherwise the first 101 —
/// every row, when `start` is past the end.
fn opensim_page<T: Clone>(rows: &[T], start: i32) -> Vec<T> {
    let count = rows.len();
    match usize::try_from(start) {
        Ok(start) if start > 0 && start < count => {
            rows.iter().skip(start).take(PAGE_ROWS).cloned().collect()
        }
        _ => rows.iter().take(PAGE_ROWS).cloned().collect(),
    }
}

/// Whether a rating the DFQ flags `flags` include admits `maturity`.
const fn rating_included(flags: DirFindFlags, maturity: Maturity) -> bool {
    match maturity {
        Maturity::Mature => flags.contains(DirFindFlags::INC_MATURE),
        Maturity::Adult => flags.contains(DirFindFlags::INC_ADULT),
        _ => flags.contains(DirFindFlags::INC_PG),
    }
}

// ---------------------------------------------------------------------------
// The index.
// ---------------------------------------------------------------------------

/// A person search can find.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Person {
    /// The resident.
    pub(crate) agent_id: AgentKey,
    /// The legacy first name.
    pub(crate) first_name: String,
    /// The legacy last name.
    pub(crate) last_name: String,
    /// Whether the person has an account here (and so is known to OpenSim's
    /// account service).
    pub(crate) has_account: bool,
}

/// A group search can find.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchedGroup {
    /// The group.
    pub(crate) group_id: GroupKey,
    /// Its name.
    pub(crate) name: String,
    /// How many members.
    pub(crate) members: i32,
    /// Whether mature.
    pub(crate) mature: bool,
    /// Whether this grid hosts it (and so its groups service knows it).
    pub(crate) hosted: bool,
}

/// A parcel search can find, simulated or listed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SearchedParcel {
    /// Its listing, as a `ParcelInfoReply` states it.
    pub(crate) details: ParcelDetails,
    /// Its category.
    pub(crate) category: ParcelCategory,
    /// Its region's rating.
    pub(crate) maturity: Maturity,
    /// Whether it is shown in search (`PF_SHOW_DIRECTORY`).
    pub(crate) shown: bool,
    /// Whether it is up for auction.
    pub(crate) auction: bool,
    /// Its land product.
    pub(crate) product_sku: String,
    /// Whether this grid simulates it.
    pub(crate) simulated: bool,
}

/// Everything a search reads, gathered from the grid when it arrives.
#[derive(Debug, Clone, Default)]
pub(crate) struct Index {
    /// The people, accounts first in the order they were registered.
    pub(crate) people: Vec<Person>,
    /// The groups.
    pub(crate) groups: Vec<SearchedGroup>,
    /// The parcels.
    pub(crate) parcels: Vec<SearchedParcel>,
    /// The classifieds, in the order they were listed.
    pub(crate) classifieds: Vec<ClassifiedInfo>,
    /// The events.
    pub(crate) events: Vec<ListedEvent>,
}

impl Index {
    /// The index of `core` as it stands, the rest of the grid included where
    /// `policy` knows it.
    fn of(core: &GridCore) -> Self {
        let policy = core.directory_policy;
        let adult = core.parcel_policy.adult_listing_bits;
        let mut index = Self {
            people: core
                .accounts()
                .map(|account| Person {
                    agent_id: account.agent_id,
                    first_name: account.config.first_name.clone(),
                    last_name: account.config.last_name.clone(),
                    has_account: true,
                })
                .collect(),
            groups: core
                .groups
                .lock()
                .search_listing()
                .into_iter()
                .map(|(group_id, name, members, mature)| SearchedGroup {
                    group_id,
                    name,
                    members: i32::try_from(members).unwrap_or(i32::MAX),
                    mature,
                    hosted: true,
                })
                .collect(),
            parcels: Vec::new(),
            classifieds: core.profiles.lock().listed_classifieds(),
            events: Vec::new(),
        };
        for region in core.regions() {
            let identity = region.script_identity(core);
            let product = region_sku(region.config.product);
            let world = region.world.lock();
            for parcel in &world.parcels {
                let Some(listing) = world.listing_by_local_id(parcel.local_id) else {
                    continue;
                };
                index.parcels.push(SearchedParcel {
                    details: listing.details(parcel, &identity, adult),
                    category: parcel.category,
                    maturity: identity.maturity,
                    shown: sl_wire::ParcelFlags::from_bits(parcel.raw_parcel_flags)
                        .contains(sl_wire::ParcelFlags::SHOW_DIRECTORY),
                    auction: parcel.auction_id != 0,
                    product_sku: product.to_owned(),
                    simulated: true,
                });
            }
            drop(world);
        }
        if policy.rest_of_grid {
            let listed = &core.directory;
            index
                .people
                .extend(listed.residents.iter().map(|resident| Person {
                    agent_id: resident.agent_id,
                    first_name: resident.first_name.clone(),
                    last_name: resident.last_name.clone(),
                    has_account: false,
                }));
            index
                .groups
                .extend(listed.groups.iter().map(|group| SearchedGroup {
                    group_id: group.group_id,
                    name: group.name.clone(),
                    members: group.members,
                    mature: group.mature,
                    hosted: false,
                }));
            for region in &listed.regions {
                index.parcels.extend(
                    region
                        .parcels
                        .iter()
                        .map(|parcel| listed_parcel(region, parcel, adult)),
                );
            }
            index.events.clone_from(&listed.events);
            index.classifieds.extend(listed.classifieds.iter().cloned());
        }
        index
    }

    /// The parcel whose grid-wide id is `parcel_id`.
    fn parcel(&self, parcel_id: ParcelKey) -> Option<&SearchedParcel> {
        self.parcels
            .iter()
            .find(|parcel| parcel.details.parcel_id == parcel_id)
    }
}

/// The search record of `parcel`, listed in `region`.
fn listed_parcel(
    region: &ListedRegion,
    parcel: &ListedParcel,
    adult: sl_proto::AdultListingBits,
) -> SearchedParcel {
    let (global_x, global_y) = region.handle().global_coordinates();
    SearchedParcel {
        details: ParcelDetails {
            parcel_id: parcel.parcel_id,
            owner_id: parcel.owner.uuid(),
            name: parcel.name.clone(),
            description: parcel.description.clone(),
            actual_area: parcel.area,
            billable_area: parcel.area,
            flags: ParcelListingFlags::new(
                region.maturity,
                parcel.owner.is_group(),
                parcel.sale_price.is_some(),
                adult,
            ),
            global_position: GlobalCoordinates::new(
                f64::from(global_x) + f64::from(parcel.corner.0),
                f64::from(global_y) + f64::from(parcel.corner.1),
                f64::from(parcel.height),
            ),
            sim_name: Some(region.name.clone()),
            snapshot_id: parcel.snapshot_id,
            dwell: parcel.dwell,
            sale_price: parcel.sale_price.clone(),
            auction_id: i32::from(parcel.auction),
        },
        category: parcel.category,
        maturity: region.maturity,
        shown: true,
        auction: parcel.auction,
        product_sku: region.product_sku.clone(),
        simulated: false,
    }
}

// ---------------------------------------------------------------------------
// The answers, as pure functions of the index.
// ---------------------------------------------------------------------------

/// An answer to one search: the replies to send, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Answer<T> {
    /// No reply at all.
    Nothing,
    /// One reply per entry (an empty entry an empty reply), each with its
    /// status.
    Replies(Vec<(Vec<T>, u32)>),
}

impl<T> Answer<T> {
    /// One reply holding `rows`, status 0.
    fn one(rows: Vec<T>) -> Self {
        Self::Replies(vec![(rows, 0)])
    }
}

/// A people row of `person`: offline, as both grids always say, with an
/// empty group and no reputation.
fn person_row(person: &Person) -> DirPeopleResult {
    DirPeopleResult {
        agent_id: person.agent_id,
        first_name: person.first_name.clone(),
        last_name: person.last_name.clone(),
        group: String::new(),
        online: false,
        reputation: 0,
    }
}

/// The nil people row Second Life answers a search that found nobody with.
fn nil_person() -> DirPeopleResult {
    DirPeopleResult {
        agent_id: AgentKey::from(Uuid::nil()),
        first_name: String::new(),
        last_name: String::new(),
        group: String::new(),
        online: false,
        reputation: 0,
    }
}

/// The answer to a people search for `text` from `start`.
pub(crate) fn people(
    policy: &DirectoryPolicy,
    index: &Index,
    text: &str,
    start: i32,
) -> Answer<DirPeopleResult> {
    let text = text.trim().to_lowercase();
    match policy.people {
        PeopleSearch::Index => {
            if text.chars().count() < MIN_TEXT_CHARS {
                return Answer::Nothing;
            }
            let wanted = words(&text);
            let mut found: Vec<&Person> = index
                .people
                .iter()
                .filter(|person| {
                    every_word_prefixes(
                        &wanted,
                        &format!("{} {}", person.first_name, person.last_name),
                    )
                })
                .collect();
            found.sort_by_key(|person| {
                (
                    person.last_name.to_lowercase(),
                    person.first_name.to_lowercase(),
                    person.agent_id.uuid(),
                )
            });
            let rows: Vec<DirPeopleResult> = found.into_iter().map(person_row).collect();
            let rows = page(&rows, start);
            if rows.is_empty() {
                Answer::one(vec![nil_person()])
            } else {
                Answer::one(rows)
            }
        }
        PeopleSearch::AccountService => {
            let mut replies = Vec::new();
            if text.is_empty() {
                replies.push((Vec::new(), 0));
            }
            let found: Vec<DirPeopleResult> = index
                .people
                .iter()
                .filter(|person| {
                    person.has_account
                        && account_matches(&text, &person.first_name, &person.last_name)
                })
                .map(person_row)
                .collect();
            replies.push((opensim_page(&found, start), 0));
            Answer::Replies(replies)
        }
    }
}

/// A group row.
fn group_row(group: &SearchedGroup) -> DirGroupResult {
    DirGroupResult {
        group_id: group.group_id,
        group_name: group.name.clone(),
        members: group.members,
        search_order: 0.0,
    }
}

/// The answer to a group search for `text` from `start` with `flags`.
pub(crate) fn groups(
    policy: &DirectoryPolicy,
    index: &Index,
    text: &str,
    flags: DirFindFlags,
    start: i32,
) -> Answer<DirGroupResult> {
    let text = text.trim().to_lowercase();
    match policy.groups {
        GroupSearch::Index => {
            let wanted = words(&text);
            let short = text.chars().count() < MIN_TEXT_CHARS;
            let mut found: Vec<&SearchedGroup> = index
                .groups
                .iter()
                .filter(|group| group.members > 0)
                .filter(|group| {
                    !group.mature
                        || flags.contains(DirFindFlags::INC_MATURE)
                        || flags.contains(DirFindFlags::INC_ADULT)
                })
                .filter(|group| !short && every_word_prefixes(&wanted, &group.name))
                .collect();
            found.sort_by_key(|group| (group.name.to_lowercase(), group.group_id.uuid()));
            let rows: Vec<DirGroupResult> = found.into_iter().map(group_row).collect();
            let rows = page(&rows, start);
            if rows.is_empty() {
                Answer::one(vec![DirGroupResult {
                    group_id: GroupKey::from(Uuid::nil()),
                    group_name: String::new(),
                    members: 0,
                    search_order: 0.0,
                }])
            } else {
                Answer::one(rows)
            }
        }
        GroupSearch::GroupsService => {
            let mut replies = Vec::new();
            if text.is_empty() {
                replies.push((Vec::new(), 0));
            }
            let found: Vec<DirGroupResult> = index
                .groups
                .iter()
                .filter(|group| group.hosted && group.members > 0)
                .filter(|group| group.name.to_lowercase().contains(text.as_str()))
                .map(group_row)
                .collect();
            replies.push((opensim_page(&found, start), 0));
            Answer::Replies(replies)
        }
    }
}

/// The text an event search names: the reference packs `upcoming|day|text`
/// (`u|0|` for the upcoming events of any name), and anything else is the
/// text itself.
fn event_text(query: &str) -> (bool, &str) {
    let mut parts = query.splitn(3, '|');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(when), Some(_day), Some(text)) => (when == "u", text),
        _ => (false, query),
    }
}

/// The answer to an event search for `query` from `start` with `flags`, at
/// `now` (UNIX seconds): the events of an included rating whose name holds
/// every word, upcoming ones (still running or yet to start) for an
/// upcoming query; one nil row and `FOUNDNONE` for none.
pub(crate) fn events(
    index: &Index,
    query: &str,
    flags: DirFindFlags,
    start: i32,
    now: u32,
) -> Answer<DirEventResult> {
    let (upcoming, text) = event_text(query);
    let wanted = words(text);
    let mut found: Vec<&ListedEvent> = index
        .events
        .iter()
        .filter(|event| rating_included(flags, event.maturity))
        .filter(|event| {
            !upcoming
                || event
                    .unix_time
                    .saturating_add(event.duration_minutes.saturating_mul(60))
                    >= now
        })
        .filter(|event| every_word_prefixes(&wanted, &event.name))
        .collect();
    found.sort_by_key(|event| (event.unix_time, event.event_id.get()));
    let rows: Vec<DirEventResult> = found
        .into_iter()
        .map(|event| DirEventResult {
            owner_id: event.owner_id,
            name: event.name.clone(),
            event_id: event.event_id,
            date: String::new(),
            unix_time: event.unix_time,
            event_flags: match event.maturity {
                Maturity::Mature => 1 << 1,
                Maturity::Adult => 1 << 2,
                _ => 0,
            },
        })
        .collect();
    let rows = page(&rows, start);
    if rows.is_empty() {
        Answer::Replies(vec![(
            vec![DirEventResult {
                owner_id: Uuid::nil(),
                name: String::new(),
                event_id: EventId::new(0),
                date: String::new(),
                unix_time: 0,
                event_flags: 0,
            }],
            STATUS_FOUND_NONE,
        )])
    } else {
        Answer::one(rows)
    }
}

/// The nil places row.
fn nil_place() -> DirPlaceResult {
    DirPlaceResult {
        parcel_id: ParcelKey::from(Uuid::nil()),
        name: String::new(),
        for_sale: false,
        auction: false,
        dwell: 0.0,
    }
}

/// The answer to a places search.
///
/// A text of one or two characters is one nil row and `SHORTSTRING`; an
/// empty one browses. The parcels shown in search of the category (any for
/// `C_ANY`, only that one otherwise — `C_NONE` is the uncategorised) and an
/// included rating whose name or description holds every word, by dwell for
/// `DFQ_DWELL_SORT` and by name otherwise.
pub(crate) fn places(
    index: &Index,
    text: &str,
    flags: DirFindFlags,
    category: ParcelCategory,
    start: i32,
) -> Answer<DirPlaceResult> {
    let text = text.trim().to_lowercase();
    let length = text.chars().count();
    if length > 0 && length < MIN_TEXT_CHARS {
        return Answer::Replies(vec![(vec![nil_place()], STATUS_SHORT_STRING)]);
    }
    let wanted = words(&text);
    let mut found: Vec<&SearchedParcel> = index
        .parcels
        .iter()
        .filter(|parcel| parcel.shown)
        .filter(|parcel| category == ParcelCategory::Any || parcel.category == category)
        .filter(|parcel| rating_included(flags, parcel.maturity))
        .filter(|parcel| {
            every_word_prefixes(
                &wanted,
                &format!("{} {}", parcel.details.name, parcel.details.description),
            )
        })
        .collect();
    if flags.contains(DirFindFlags::DWELL_SORT) {
        found.sort_by(|one, other| {
            other
                .details
                .dwell
                .total_cmp(&one.details.dwell)
                .then_with(|| one.details.name.cmp(&other.details.name))
                .then_with(|| {
                    one.details
                        .parcel_id
                        .uuid()
                        .cmp(&other.details.parcel_id.uuid())
                })
        });
    } else {
        found.sort_by_key(|parcel| {
            (
                parcel.details.name.to_lowercase(),
                parcel.details.parcel_id.uuid(),
            )
        });
    }
    let rows: Vec<DirPlaceResult> = found
        .into_iter()
        .map(|parcel| DirPlaceResult {
            parcel_id: parcel.details.parcel_id,
            name: parcel.details.name.clone(),
            for_sale: parcel.details.sale_price.is_some(),
            auction: parcel.auction,
            dwell: parcel.details.dwell,
        })
        .collect();
    let rows = page(&rows, start);
    if rows.is_empty() {
        Answer::Replies(vec![(vec![nil_place()], STATUS_FOUND_NONE)])
    } else {
        Answer::one(rows)
    }
}

/// The land search a `DirLandQuery` asks for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LandQuery {
    /// Its flags.
    pub(crate) flags: DirFindFlags,
    /// The kinds of sale.
    pub(crate) search_type: LandSearchType,
    /// The price limit.
    pub(crate) price: i32,
    /// The area limit.
    pub(crate) area: i32,
    /// The first row.
    pub(crate) start: i32,
}

/// The rows of a land search: the parcels for sale of an included rating
/// (and of an auction for `ST_AUCTION`, only), within the price and area
/// limits asked for, sorted as asked — dearest first for `DFQ_PRICE_SORT`
/// without `DFQ_SORT_ASC` — one page, or one nil row past the end.
pub(crate) fn land(index: &Index, query: LandQuery) -> Vec<DirLandResult> {
    let flags = query.flags;
    let mut found: Vec<&SearchedParcel> = index
        .parcels
        .iter()
        .filter(|parcel| parcel.details.sale_price.is_some())
        .filter(|parcel| rating_included(flags, parcel.maturity))
        .filter(|parcel| {
            query.search_type.contains(LandSearchType::ALL)
                || !query.search_type.contains(LandSearchType::AUCTION)
                || parcel.auction
        })
        .filter(|parcel| {
            !flags.contains(DirFindFlags::LIMIT_BY_PRICE)
                || parcel
                    .details
                    .sale_price
                    .as_ref()
                    .is_some_and(|price| price.0 <= u64::try_from(query.price).unwrap_or(0))
        })
        .filter(|parcel| {
            !flags.contains(DirFindFlags::LIMIT_BY_AREA)
                || parcel.details.actual_area.0 >= u32::try_from(query.area).unwrap_or(0)
        })
        .collect();
    let price = |parcel: &SearchedParcel| parcel.details.sale_price.as_ref().map_or(0, |p| p.0);
    let area = |parcel: &SearchedParcel| u64::from(parcel.details.actual_area.0.max(1));
    found.sort_by(|one, other| {
        let ordered = if flags.contains(DirFindFlags::PRICE_SORT) {
            price(one).cmp(&price(other))
        } else if flags.contains(DirFindFlags::AREA_SORT) {
            area(one).cmp(&area(other))
        } else if flags.contains(DirFindFlags::PER_METER_SORT) {
            u128::from(price(one))
                .saturating_mul(u128::from(area(other)))
                .cmp(&u128::from(price(other)).saturating_mul(u128::from(area(one))))
        } else {
            one.details.name.cmp(&other.details.name)
        };
        let ordered = if flags.contains(DirFindFlags::SORT_ASC)
            || !(flags.contains(DirFindFlags::PRICE_SORT)
                || flags.contains(DirFindFlags::AREA_SORT)
                || flags.contains(DirFindFlags::PER_METER_SORT))
        {
            ordered
        } else {
            ordered.reverse()
        };
        ordered.then_with(|| {
            one.details
                .parcel_id
                .uuid()
                .cmp(&other.details.parcel_id.uuid())
        })
    });
    let rows: Vec<DirLandResult> = found
        .into_iter()
        .map(|parcel| DirLandResult {
            parcel_id: parcel.details.parcel_id,
            name: parcel.details.name.clone(),
            auction: parcel.auction,
            for_sale: true,
            sale_price: parcel.details.sale_price.clone(),
            actual_area: parcel.details.actual_area,
            product_sku: Some(parcel.product_sku.clone()),
        })
        .collect();
    let rows = page(&rows, query.start);
    if rows.is_empty() {
        vec![DirLandResult {
            parcel_id: ParcelKey::from(Uuid::nil()),
            name: String::new(),
            auction: false,
            for_sale: false,
            sale_price: None,
            actual_area: LandArea(0),
            product_sku: None,
        }]
    } else {
        rows
    }
}

/// The answer to a classified search: the classifieds of the category (any
/// for `AnyCategory`) and an included rating (in the classifieds' own bits:
/// a mature one for moderate or adult, any other for general) whose name or
/// description holds every word; an empty reply and `FOUNDNONE` for none.
///
/// A query with none of the rating bits — one sent the `DFQ_*` bits, whose
/// rating bits lie elsewhere — finds what every rating does, as aditi
/// answered it (2026-12-07).
pub(crate) fn classifieds(
    index: &Index,
    text: &str,
    flags: ClassifiedQueryFlags,
    category: ClassifiedCategory,
    start: i32,
) -> (Vec<DirClassifiedResult>, u32) {
    let wanted = words(text);
    let rows: Vec<DirClassifiedResult> = index
        .classifieds
        .iter()
        .filter(|classified| {
            category == ClassifiedCategory::AnyCategory || classified.category == category
        })
        .filter(|classified| {
            let any_rating = ClassifiedQueryFlags::INC_PG
                .union(ClassifiedQueryFlags::INC_MATURE)
                .union(ClassifiedQueryFlags::INC_ADULT);
            if flags.bits() & any_rating.bits() == 0 {
                true
            } else if classified.classified_flags & CLASSIFIED_FLAG_MATURE == 0 {
                flags.contains(ClassifiedQueryFlags::INC_PG)
            } else {
                flags.contains(ClassifiedQueryFlags::INC_MATURE)
                    || flags.contains(ClassifiedQueryFlags::INC_ADULT)
            }
        })
        .filter(|classified| {
            every_word_prefixes(
                &wanted,
                &format!("{} {}", classified.name, classified.description),
            )
        })
        .map(|classified| DirClassifiedResult {
            classified_id: classified.classified_id,
            name: classified.name.clone(),
            classified_flags: classified.classified_flags,
            creation_date: classified.creation_date,
            expiration_date: classified.expiration_date,
            price_for_listing: classified.price_for_listing.clone(),
        })
        .collect();
    let rows = page(&rows, start);
    let status = if rows.is_empty() {
        STATUS_FOUND_NONE
    } else {
        0
    };
    (rows, status)
}

/// The rows of a land holdings lookup: the parcels `owner` owns, one nil row
/// for none.
pub(crate) fn holdings(index: &Index, owner: Uuid) -> Vec<PlacesResult> {
    let rows: Vec<PlacesResult> = index
        .parcels
        .iter()
        .filter(|parcel| parcel.details.owner_id == owner)
        .map(|parcel| PlacesResult {
            owner_id: parcel.details.owner_id,
            name: parcel.details.name.clone(),
            description: parcel.details.description.clone(),
            actual_area: parcel.details.actual_area,
            billable_area: parcel.details.billable_area,
            flags: parcel.details.flags.bits(),
            global_position: parcel.details.global_position,
            sim_name: parcel.details.sim_name.clone(),
            snapshot_id: parcel.details.snapshot_id,
            dwell: parcel.details.dwell,
            price: parcel.details.sale_price.clone().unwrap_or(LindenAmount(0)),
            product_sku: Some(parcel.product_sku.clone()),
        })
        .collect();
    if rows.is_empty() {
        vec![PlacesResult {
            owner_id: Uuid::nil(),
            name: String::new(),
            description: String::new(),
            actual_area: LandArea(0),
            billable_area: LandArea(0),
            flags: 0,
            global_position: GlobalCoordinates::new(0.0, 0.0, 0.0),
            sim_name: None,
            snapshot_id: None,
            dwell: 0.0,
            price: LindenAmount(0),
            product_sku: None,
        }]
    } else {
        rows
    }
}

/// The UDP avatar picker's answer to `name`.
pub(crate) fn udp_picker(
    policy: &DirectoryPolicy,
    index: &Index,
    name: &str,
) -> Vec<AvatarPickerResult> {
    let row = |agent_id: AgentKey, first: &str, last: &str| AvatarPickerResult {
        avatar_id: agent_id,
        first_name: first.to_owned(),
        last_name: last.to_owned(),
        username: String::new(),
        display_name: String::new(),
    };
    match policy.udp_picker {
        UdpPicker::NilRow => vec![row(AgentKey::from(Uuid::nil()), "", "")],
        UdpPicker::AccountService => index
            .people
            .iter()
            .filter(|person| {
                person.has_account && account_matches(name, &person.first_name, &person.last_name)
            })
            .map(|person| row(person.agent_id, &person.first_name, &person.last_name))
            .collect(),
    }
}

/// The display-name record of `person`, as the picker capability states it
/// under `cap`.
fn picker_record(cap: CapPicker, person: &Person) -> sl_wire::DisplayName {
    let mut record =
        crate::world::AvatarIdentity::new(person.agent_id, &person.first_name, &person.last_name)
            .display_name_record();
    record.display_name_expires = String::new();
    if cap == CapPicker::AccountService {
        record.display_name_next_update = String::new();
    }
    record
}

/// The picker capability's answer to `names`, at most `page_size` residents.
pub(crate) fn cap_picker(
    policy: &DirectoryPolicy,
    index: &Index,
    names: &str,
    page_size: u32,
) -> Vec<sl_wire::DisplayName> {
    let limit = usize::try_from(page_size).unwrap_or(usize::MAX);
    match policy.cap_picker {
        CapPicker::Index => {
            let wanted = words(&names.replace('.', " "));
            if wanted.is_empty() {
                return Vec::new();
            }
            index
                .people
                .iter()
                .map(|person| picker_record(CapPicker::Index, person))
                .filter(|record| {
                    let haystack = format!(
                        "{} {} {} {}",
                        record.username,
                        record.display_name,
                        record.legacy_first_name,
                        record.legacy_last_name
                    )
                    .to_lowercase()
                    .replace('.', " ");
                    wanted.iter().all(|word| haystack.contains(word.as_str()))
                })
                .take(limit)
                .collect()
        }
        CapPicker::AccountService => index
            .people
            .iter()
            .filter(|person| {
                person.has_account && account_matches(names, &person.first_name, &person.last_name)
            })
            .map(|person| picker_record(CapPicker::AccountService, person))
            .take(limit)
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// The session's half.
// ---------------------------------------------------------------------------

/// Answers an `AvatarPickerSearch` GET for `names` on `core`.
pub(crate) fn avatar_picker_search(
    core: &GridCore,
    names: &str,
    page_size: u32,
) -> Vec<sl_wire::DisplayName> {
    cap_picker(&core.directory_policy, &Index::of(core), names, page_size)
}

/// Sends every reply of `answer` with `send`.
fn send_each<T>(
    answer: Answer<T>,
    what: &str,
    mut send: impl FnMut(&[T], u32) -> Result<(), sl_proto::Error>,
) {
    if let Answer::Replies(replies) = answer {
        for (rows, status) in replies {
            warn_on(send(&rows, status), what);
        }
    }
}

/// Answers the searches one session's client sends, for as long as the
/// session lasts.
pub(crate) async fn run_directory_responder(core: Arc<GridCore>, shared: SharedSim) {
    let agent = shared.state.lock().await.avatar.agent_id;
    let mut events = shared.subscribe_events();
    let mut closed_rx = shared.closed_tx.subscribe();
    let mut shutdown_rx = shared.shutdown_rx.clone();
    loop {
        if *closed_rx.borrow_and_update() || *shutdown_rx.borrow_and_update() {
            break;
        }
        let received = tokio::select! {
            received = events.recv() => received,
            changed = closed_rx.changed() => {
                if changed.is_err() || *closed_rx.borrow() {
                    break;
                }
                continue;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
        };
        match received {
            Ok(event) => answer(&core, &shared, agent, &event).await,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!("directory responder missed {missed} events");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Whether `event` is a search this responder answers.
const fn is_search(event: &ServerEvent) -> bool {
    matches!(
        event,
        ServerEvent::DirFindQuery { .. }
            | ServerEvent::DirPlacesQuery { .. }
            | ServerEvent::DirLandQuery { .. }
            | ServerEvent::DirClassifiedQuery { .. }
            | ServerEvent::AvatarPickerRequest { .. }
            | ServerEvent::PlacesQuery { .. }
            | ServerEvent::RequestParcelInfo { .. }
    )
}

/// The listing of the parcel at the place `parcel_id` names: the id the
/// `RemoteParcelRequest` capability gives for a location in a region other
/// than the asker's. It is answered under that same id.
fn listing_at_place(core: &GridCore, parcel_id: ParcelKey) -> Option<ParcelDetails> {
    let place = sl_wire::FakeParcelId::parse(parcel_id.uuid())?;
    let region = core
        .regions()
        .find(|region| region.handle() == place.region_handle)?;
    let identity = region.script_identity(core);
    let world = region.world.lock();
    let parcel = world.parcel_at(f32::from(place.x), f32::from(place.y))?;
    let listing = world.listing_by_local_id(parcel.local_id)?;
    let details = listing.details(parcel, &identity, core.parcel_policy.adult_listing_bits);
    drop(world);
    Some(ParcelDetails {
        parcel_id,
        ..details
    })
}

/// Answers one search; any other event is not this responder's.
async fn answer(core: &GridCore, shared: &SharedSim, agent: AgentKey, event: &ServerEvent) {
    if !is_search(event) {
        return;
    }
    let policy = core.directory_policy;
    let index = Index::of(core);
    let now_unix = core.wall.unix_seconds_u32();
    let here = Arc::clone(&shared.state.lock().await.world);
    let now = shared.now();
    shared
        .with_state(|state| {
            let sim = &mut state.sim;
            match event {
                ServerEvent::DirFindQuery {
                    query_id,
                    query_text,
                    flags,
                    query_start,
                } => {
                    if flags.contains(DirFindFlags::PEOPLE) {
                        send_each(
                            people(&policy, &index, query_text, *query_start),
                            "a people search",
                            |rows, _status| sim.send_dir_people_reply(*query_id, rows, now),
                        );
                    } else if flags.contains(DirFindFlags::GROUPS) {
                        send_each(
                            groups(&policy, &index, query_text, *flags, *query_start),
                            "a group search",
                            |rows, _status| sim.send_dir_groups_reply(*query_id, rows, now),
                        );
                    } else if policy.index_searches
                        && (flags.contains(DirFindFlags::DATE_EVENTS)
                            || flags.contains(DirFindFlags::EVENTS))
                    {
                        send_each(
                            events(&index, query_text, *flags, *query_start, now_unix),
                            "an event search",
                            |rows, status| sim.send_dir_events_reply(*query_id, rows, status, now),
                        );
                    }
                }
                ServerEvent::DirPlacesQuery {
                    query_id,
                    query_text,
                    flags,
                    category,
                    sim_name: _,
                    query_start,
                } if policy.index_searches => send_each(
                    places(&index, query_text, *flags, *category, *query_start),
                    "a places search",
                    |rows, status| sim.send_dir_places_reply(*query_id, rows, status, now),
                ),
                ServerEvent::DirLandQuery {
                    query_id,
                    flags,
                    search_type,
                    price,
                    area,
                    query_start,
                } if policy.index_searches => {
                    let rows = land(
                        &index,
                        LandQuery {
                            flags: *flags,
                            search_type: *search_type,
                            price: *price,
                            area: *area,
                            start: *query_start,
                        },
                    );
                    warn_on(
                        sim.enqueue_dir_land_reply(*query_id, &rows),
                        "a land search",
                    );
                }
                ServerEvent::DirClassifiedQuery {
                    query_id,
                    query_text,
                    flags,
                    category,
                    query_start,
                } if policy.index_searches => {
                    let (rows, status) =
                        classifieds(&index, query_text, *flags, *category, *query_start);
                    warn_on(
                        sim.send_dir_classified_reply(*query_id, &rows, status, now),
                        "a classified search",
                    );
                }
                ServerEvent::AvatarPickerRequest { query_id, name } => warn_on(
                    sim.send_avatar_picker_reply(
                        *query_id,
                        &udp_picker(&policy, &index, name),
                        now,
                    ),
                    "an avatar picker search",
                ),
                ServerEvent::PlacesQuery {
                    query_id,
                    transaction_id,
                    flags,
                    ..
                } if policy.index_searches => {
                    let owner = if flags.contains(DirFindFlags::GROUP_OWNED) {
                        *query_id
                    } else {
                        agent.uuid()
                    };
                    warn_on(
                        sim.enqueue_places_reply(
                            *query_id,
                            *transaction_id,
                            &holdings(&index, owner),
                        ),
                        "a land holdings lookup",
                    );
                }
                // A parcel of the region the asker stands in is the region's
                // to answer (`crate::world`); one anywhere else on the grid,
                // or listed in the rest of it, is answered here.
                ServerEvent::RequestParcelInfo { parcel_id } => {
                    let local = here.lock().listing_by_parcel_id(*parcel_id).is_some();
                    let details = index
                        .parcel(*parcel_id)
                        .map(|parcel| parcel.details.clone())
                        .or_else(|| listing_at_place(core, *parcel_id));
                    if let Some(details) = details.filter(|_| !local) {
                        warn_on(
                            sim.send_parcel_info_reply(&details, now),
                            "a parcel listing",
                        );
                    }
                }
                _other => {}
            }
        })
        .await;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{DirFindFlags, Maturity, ParcelCategory};
    use sl_types::key::{AgentKey, GroupKey, OwnerKey, ParcelKey};
    use sl_types::map::LandArea;
    use sl_types::money::LindenAmount;
    use uuid::Uuid;

    use super::{
        Answer, CapPicker, DirectoryPolicy, GroupSearch, Index, LandQuery, ListedParcel,
        ListedRegion, PeopleSearch, Person, STATUS_FOUND_NONE, STATUS_SHORT_STRING, SearchedGroup,
        UdpPicker, account_matches, like, opensim_page, page,
    };

    /// Second Life's policy.
    const SL: DirectoryPolicy = DirectoryPolicy {
        people: PeopleSearch::Index,
        groups: GroupSearch::Index,
        index_searches: true,
        udp_picker: UdpPicker::NilRow,
        cap_picker: CapPicker::Index,
        rest_of_grid: true,
    };

    /// OpenSim's policy.
    const OS: DirectoryPolicy = DirectoryPolicy {
        people: PeopleSearch::AccountService,
        groups: GroupSearch::GroupsService,
        index_searches: false,
        udp_picker: UdpPicker::AccountService,
        cap_picker: CapPicker::AccountService,
        rest_of_grid: false,
    };

    /// A person.
    fn person(id: u128, first: &str, last: &str, has_account: bool) -> Person {
        Person {
            agent_id: AgentKey::from(Uuid::from_u128(id)),
            first_name: first.to_owned(),
            last_name: last.to_owned(),
            has_account,
        }
    }

    /// Three accounts and many listed Lindens.
    fn index() -> Index {
        let mut people = vec![
            person(1, "Quill", "Tester", true),
            person(2, "Bystander", "Tester", true),
            person(3, "Onlooker", "Tester", true),
        ];
        for n in 0..250_u128 {
            people.push(person(
                n.saturating_add(100),
                &format!("Resident{n:03}"),
                "Linden",
                false,
            ));
        }
        Index {
            people,
            ..Index::default()
        }
    }

    /// The agent ids of a people answer's replies.
    fn ids(answer: &Answer<sl_proto::DirPeopleResult>) -> Vec<Vec<u128>> {
        match answer {
            Answer::Nothing => Vec::new(),
            Answer::Replies(replies) => replies
                .iter()
                .map(|(rows, _status)| {
                    rows.iter()
                        .map(|row| row.agent_id.uuid().as_u128())
                        .collect()
                })
                .collect(),
        }
    }

    #[test]
    fn like_matches_as_sqlite_does() {
        assert!(like("Quill", "qu%"));
        assert!(like("Quill", "Q_ill"));
        assert!(like("Quill", "%"));
        assert!(!like("Quill", "ill%"));
        assert!(like("Quill", "%ill"));
        assert!(!like("", "a%"));
    }

    #[test]
    fn opensim_drops_short_words_with_its_skip() {
        assert!(account_matches("Quill Tester", "Quill", "Tester"));
        // First name or last name: every Tester matches a full name.
        assert!(account_matches("Quill Tester", "Bystander", "Tester"));
        assert!(!account_matches("Quill Tester", "Bystander", "Other"));
        // Short words are dropped; nothing left matches nobody.
        assert!(!account_matches("", "Quill", "Tester"));
        assert!(!account_matches("ab", "Quill", "Tester"));
        // The loop steps past the word moved into a dropped one's place: of
        // "ab cd quill" the "cd" survives as the first word.
        assert!(account_matches("ab cd quill", "cdx", "Nobody"));
        assert!(!account_matches("ab cd quill", "quill", "Nobody"));
        // Three words left match nobody.
        assert!(!account_matches("one two three", "one", "two"));
    }

    #[test]
    fn second_life_pages_people_with_a_marker_row() -> Result<(), String> {
        let index = index();
        let first = people(&SL, &index, "linden", 0);
        let second = people(&SL, &index, "Linden", 100);
        let (first, second) = (ids(&first), ids(&second));
        let first = first.first().ok_or("page one has no reply")?;
        let second = second.first().ok_or("page two has no reply")?;
        assert_eq!(first.len(), 101);
        assert_eq!(second.len(), 101);
        assert_eq!(
            first.last(),
            second.first(),
            "the marker row starts page two"
        );
        assert_eq!(ids(&people(&SL, &index, "Quill Tester", 0)), vec![vec![1]]);
        assert_eq!(people(&SL, &index, "ab", 0), Answer::Nothing);
        assert_eq!(people(&SL, &index, "", 0), Answer::Nothing);
        assert_eq!(ids(&people(&SL, &index, "qqqqxjjjzzv", 0)), vec![vec![0]]);
        Ok(())
    }

    use super::{events, groups, holdings, land, people, places};

    #[test]
    fn opensim_searches_its_accounts_only() {
        let index = index();
        assert_eq!(
            ids(&people(&OS, &index, "Quill Tester", 0)),
            vec![vec![1, 2, 3]]
        );
        assert_eq!(ids(&people(&OS, &index, "linden", 0)), vec![Vec::new()]);
        assert_eq!(
            ids(&people(&OS, &index, "", 0)),
            vec![Vec::new(), Vec::new()]
        );
        assert_eq!(ids(&people(&OS, &index, "ab", 0)), vec![Vec::new()]);
    }

    #[test]
    fn opensim_paging_returns_everything_past_the_end() {
        let rows: Vec<u32> = (0..5).collect();
        assert_eq!(opensim_page(&rows, 100), rows);
        assert_eq!(opensim_page(&rows, 2), vec![2, 3, 4]);
        let many: Vec<u32> = (0..300).collect();
        assert_eq!(opensim_page(&many, 0).len(), 101);
        assert_eq!(page(&many, 250).len(), 50);
    }

    #[test]
    fn groups_differ_by_grid() {
        let mut index = index();
        index.groups = vec![
            SearchedGroup {
                group_id: GroupKey::from(Uuid::from_u128(7)),
                name: "Linden Lovers".to_owned(),
                members: 3,
                mature: false,
                hosted: true,
            },
            SearchedGroup {
                group_id: GroupKey::from(Uuid::from_u128(8)),
                name: "Listed Lindens".to_owned(),
                members: 30,
                mature: true,
                hosted: false,
            },
        ];
        let every = DirFindFlags::GROUPS
            .union(DirFindFlags::INC_PG)
            .union(DirFindFlags::INC_MATURE);
        let rows = |answer: Answer<sl_proto::DirGroupResult>| match answer {
            Answer::Nothing => vec![],
            Answer::Replies(replies) => replies
                .into_iter()
                .map(|(rows, _)| {
                    rows.iter()
                        .map(|row| row.group_id.uuid().as_u128())
                        .collect::<Vec<_>>()
                })
                .collect(),
        };
        assert_eq!(
            rows(groups(&SL, &index, "lind", every, 0)),
            vec![vec![7, 8]]
        );
        assert_eq!(
            rows(groups(
                &SL,
                &index,
                "lind",
                DirFindFlags::GROUPS.union(DirFindFlags::INC_PG),
                0
            )),
            vec![vec![7]]
        );
        assert_eq!(rows(groups(&OS, &index, "inden", every, 0)), vec![vec![7]]);
        assert_eq!(
            rows(groups(&OS, &index, "", every, 0)),
            vec![vec![], vec![7]]
        );
    }

    /// A listed region of `maturity` with parcels named `Linden Place <n>`.
    fn region(maturity: Maturity, parcels: Vec<ListedParcel>) -> ListedRegion {
        ListedRegion {
            name: sl_types::map::RegionName::try_new("Searchable")
                .unwrap_or_else(|_| unreachable!()),
            grid_x: 2000,
            grid_y: 2000,
            maturity,
            product_sku: "023".to_owned(),
            parcels,
        }
    }

    /// A parcel.
    fn parcel(
        id: u128,
        name: &str,
        category: ParcelCategory,
        dwell: f32,
        sale: Option<u64>,
    ) -> ListedParcel {
        ListedParcel {
            parcel_id: ParcelKey::from(Uuid::from_u128(id)),
            name: name.to_owned(),
            description: String::new(),
            owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xAA))),
            corner: (0.0, 0.0),
            height: 20.0,
            area: LandArea(512),
            category,
            dwell,
            sale_price: sale.map(LindenAmount),
            auction: false,
            snapshot_id: None,
        }
    }

    /// The index of `region`.
    fn parcels_index(region: &ListedRegion) -> Index {
        Index {
            parcels: region
                .parcels
                .iter()
                .map(|listed| {
                    super::listed_parcel(region, listed, sl_proto::AdultListingBits::AdultAndMature)
                })
                .collect(),
            ..Index::default()
        }
    }

    #[test]
    fn places_filter_sort_and_refuse_a_short_text() {
        let region = region(
            Maturity::Pg,
            vec![
                parcel(1, "Linden Shore", ParcelCategory::None, 5.0, None),
                parcel(2, "Linden Hill", ParcelCategory::Linden, 9.0, None),
                parcel(3, "Elsewhere", ParcelCategory::None, 50.0, None),
            ],
        );
        let index = parcels_index(&region);
        let every = DirFindFlags::INC_PG.union(DirFindFlags::DWELL_SORT);
        let ids = |answer: Answer<sl_proto::DirPlaceResult>| match answer {
            Answer::Nothing => vec![],
            Answer::Replies(replies) => replies
                .into_iter()
                .map(|(rows, status)| {
                    (
                        rows.iter()
                            .map(|row| row.parcel_id.uuid().as_u128())
                            .collect::<Vec<_>>(),
                        status,
                    )
                })
                .collect(),
        };
        assert_eq!(
            ids(places(&index, "linden", every, ParcelCategory::Any, 0)),
            vec![(vec![2, 1], 0)]
        );
        assert_eq!(
            ids(places(&index, "linden", every, ParcelCategory::None, 0)),
            vec![(vec![1], 0)]
        );
        assert_eq!(
            ids(places(&index, "", every, ParcelCategory::Linden, 0)),
            vec![(vec![2], 0)]
        );
        assert_eq!(
            ids(places(&index, "ab", every, ParcelCategory::Any, 0)),
            vec![(vec![0], STATUS_SHORT_STRING)]
        );
        assert_eq!(
            ids(places(
                &index,
                "linden",
                DirFindFlags::INC_MATURE,
                ParcelCategory::Any,
                0
            )),
            vec![(vec![0], STATUS_FOUND_NONE)]
        );
    }

    #[test]
    fn land_is_dearest_first_with_its_product_and_a_nil_row_past_the_end() {
        let region = region(
            Maturity::Mature,
            vec![
                parcel(1, "Cheap", ParcelCategory::None, 0.0, Some(10)),
                parcel(2, "Dear", ParcelCategory::None, 0.0, Some(9_000)),
                parcel(3, "Not For Sale", ParcelCategory::None, 0.0, None),
            ],
        );
        let index = parcels_index(&region);
        let query = |flags: DirFindFlags, start: i32| LandQuery {
            flags: flags
                .union(DirFindFlags::FOR_SALE)
                .union(DirFindFlags::PRICE_SORT),
            search_type: sl_proto::LandSearchType::ALL,
            price: 0,
            area: 0,
            start,
        };
        let rows = land(&index, query(DirFindFlags::INC_MATURE, 0));
        assert_eq!(
            rows.iter()
                .map(|row| (row.parcel_id.uuid().as_u128(), row.product_sku.clone()))
                .collect::<Vec<_>>(),
            vec![(2, Some("023".to_owned())), (1, Some("023".to_owned()))]
        );
        let nil_row = |rows: Vec<sl_proto::DirLandResult>| {
            rows.len() == 1
                && rows
                    .first()
                    .is_some_and(|row| row.parcel_id.uuid().is_nil())
        };
        assert!(nil_row(land(&index, query(DirFindFlags::INC_MATURE, 100))));
        assert!(nil_row(land(&index, query(DirFindFlags::INC_PG, 0))));
    }

    #[test]
    fn holdings_and_events_answer_nil_rows_for_none() -> Result<(), String> {
        let index = Index::default();
        let rows = holdings(&index, Uuid::from_u128(1));
        assert_eq!(rows.len(), 1);
        assert!(rows.first().is_some_and(|row| row.owner_id.is_nil()));
        let every = DirFindFlags::DATE_EVENTS.union(DirFindFlags::INC_PG);
        let Answer::Replies(replies) = events(&index, "u|0|", every, 0, 0) else {
            return Err("an event search is answered".to_owned());
        };
        assert_eq!(replies.len(), 1);
        let (rows, status) = replies.first().ok_or("no reply")?;
        assert_eq!(*status, STATUS_FOUND_NONE);
        assert_eq!(rows.len(), 1);
        assert!(rows.first().is_some_and(|row| row.owner_id.is_nil()));
        Ok(())
    }
}
