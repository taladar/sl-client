//! Profiles: each avatar's profile, interests, private notes, picks and
//! classifieds, held by the grid (a `ProfileStore` on its `GridCore`) and
//! answered by a responder (`run_profiles_responder`) on each session, over
//! UDP and, where the flavour grants it, the `AgentProfile` capability.
//!
//! What each live grid answers was measured by the `profiles` conformance case
//! on aditi and the local OpenSim (2026-10-15, `book/src/gridspec/profiles.md`),
//! and every divergence is a field of [`ProfilesPolicy`]:
//!
//! | | Second Life | OpenSim |
//! | --- | --- | --- |
//! | a profile over UDP | the caption byte `1`, the publish flag, the groups; texts cut to 500 bytes | no caption, no publish flag, no groups |
//! | an edit of one's profile | nothing said | the profile and the interests again |
//! | `AgentProfile` | the whole profile, notes and picks; PUTs of any key | no capability |
//! | a pick's `User` and place | "Governor Linden"; where the client said; no region | the parcel's name; where the agent stands; the region |
//! | a pick deleted | nothing said | the emptied list |
//! | a classified listed | under L$50 refused with an alert; else charged, its record and click counts said | free, nothing said |
//! | a classified's record | estate 1, no names, the flags as sent, no expiry | the estate as sent, the region's and parcel's names, an unrated one rated PG, an expiry |
//! | a classified edited | its record and counts said | nothing said |
//! | a classified deleted | gone, nothing said | an alert; it stays (OpenSim's profiles service misspells the delete's parameter) |
//!
//! Both grids store interests and notes and say nothing about either, answer
//! the three generic list requests, and make or edit a pick with the owner's
//! list and the pick's record, unasked.
//!
//! An avatar of the region that is no account is a scripted or a fixture NPC,
//! answered as OpenSim's profile module answers one (`UserProfileModule`): the
//! about text and picture a script set, the caption "Non Player Character
//! (NPC)", no notes about it.
//!
//! A god's delete of somebody's pick or classified (`PickGodDelete`,
//! `ClassifiedGodDelete`) does nothing, whoever sends it, as on both grids
//! the census `god-tools` measured: OpenSim subscribes nothing to either, and
//! Second Life ignores a resident's.
//!
//! Not modelled: a partner, click counts that count, and a classified's
//! listing renewing.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

use sl_proto::{
    AgentProfileAnswer, AgentProfilePick, AgentProfileWrite, AvatarClassified,
    AvatarGroupMembership, AvatarInterests, AvatarPick, AvatarProperties, ClassifiedClickStats,
    ClassifiedInfo, ClassifiedUpdate, InterestsUpdate, LandArea, MoneyBalance, MoneyTransaction,
    PickInfo, PickKey, PickUpdate, ProfileImage, ProfileUpdate, ServerEvent, SimSession,
};
use sl_types::key::{AgentKey, ClassifiedKey, OwnerKey, ParcelKey, TextureKey};
use sl_types::map::{GlobalCoordinates, RegionName};
use sl_types::money::LindenAmount;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::driver::{SharedSim, SimState};
use crate::runtime::GridCore;
use crate::social::warn_on;

/// The `AVATAR_ALLOW_PUBLISH` profile flag.
const ALLOW_PUBLISH: u32 = 0x1;

/// The `AVATAR_MATURE_PUBLISH` profile flag.
const MATURE_PUBLISH: u32 = 0x2;

/// The `AVATAR_ONLINE` profile flag.
const ONLINE: u32 = 0x10;

/// The transaction type of a classified's listing fee
/// (`TRANS_CLASSIFIED_CHARGE`).
const CLASSIFIED_CHARGE_TRANSACTION: i32 = 1103;

/// What Second Life charges at least to list a classified (the reference's
/// `MINIMUM_PRICE_FOR_LISTING`).
pub const SECOND_LIFE_MINIMUM_LISTING_PRICE: u64 = 50;

/// What Second Life's pick reads as its `User`.
pub const SECOND_LIFE_PICK_USER: &str = "Governor Linden";

/// What Second Life says to a listing under its minimum price.
pub const SECOND_LIFE_INVALID_LISTING_PRICE: &str =
    "Invalid price for listing, classified not published.";

/// Who Second Life says a listing fee was paid to.
pub const SECOND_LIFE_LISTING_PAYEE: &str = "Commerce Linden";

/// What OpenSim says to every classified delete: its profiles service
/// misspells the delete's SQL parameter (one `s` short), so the delete always
/// fails, and `LLClientView` puts a slash in front of a non-modal alert.
pub const OPENSIM_CLASSIFIED_DELETE_FAILED: &str = "/Error deleting classified";

/// What OpenSim says to notes about an NPC.
const OPENSIM_NO_NPC_NOTES: &str = "Notes for NPCs not available";

/// The caption OpenSim gives an NPC's profile.
const NPC_CAPTION: &str = "Non Player Character (NPC)";

/// The first-life text OpenSim gives an NPC's profile.
const NPC_FIRST_LIFE: &str = "NPCs have no life";

/// The skills text OpenSim gives an NPC's interests.
const NPC_SKILLS: &str = "Getting into trouble";

/// The languages text OpenSim gives an NPC's interests.
const NPC_LANGUAGES: &str = "Droidspeak";

/// The bytes Second Life's UDP profile reply keeps of an about text.
pub const SECOND_LIFE_UDP_TEXT_LIMIT: usize = 500;

/// How long an OpenSim classified lists for: seven days for one flagged `2`,
/// a year for any other (`SQLiteUserProfilesData.UpdateClassifiedRecord`).
const OPENSIM_SHORT_LISTING_SECS: u32 = 7 * 24 * 60 * 60;

/// See [`OPENSIM_SHORT_LISTING_SECS`].
const OPENSIM_LONG_LISTING_SECS: u32 = 365 * 24 * 60 * 60;

/// The classified flags OpenSim counts as a rating; a classified with none of
/// them is rated PG (`0x4`) as it arrives (`LLClientView`).
const OPENSIM_RATING_FLAGS: u8 = 0x4e;

/// The PG rating flag OpenSim gives an unrated classified.
const OPENSIM_PG_FLAG: u8 = 0x4;

/// How a grid runs profiles
/// ([`ImitatedGrid::profiles_policy`](crate::ImitatedGrid::profiles_policy)).
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one measured divergence between the two grids"
)]
#[expect(
    clippy::module_name_repetitions,
    reason = "read where it is used, `ImitatedGrid::profiles_policy`, beside the other \
              policies, where a bare `Policy` would say nothing"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfilesPolicy {
    /// The account caption index a profile states, `None` for none: Second
    /// Life's `1`, which UDP sends as the one byte.
    pub caption: Option<u8>,
    /// Whether a UDP profile's flags carry the publish flag.
    pub publish_in_flags: bool,
    /// Whether a UDP profile read is followed by the avatar's groups.
    pub groups_in_reply: bool,
    /// How many bytes of an about text a UDP profile reply keeps; `None` for
    /// all of them.
    pub udp_text_limit: Option<usize>,
    /// Whether an edit of one's own profile over UDP is answered with the
    /// profile and the interests.
    pub edit_echoed: bool,
    /// What a pick records of where it is.
    pub pick_place: PickPlace,
    /// Whether a pick's delete is answered with the owner's emptied list.
    pub pick_delete_lists: bool,
    /// What listing a classified costs; `None` for nothing.
    pub listing_price: Option<ListingPrice>,
    /// What a classified records.
    pub classified_record: ClassifiedRecord,
    /// Whether a classified's listing or edit is answered with its record,
    /// and every record of one with its click counts.
    pub classified_told: bool,
    /// The alert every classified delete fails with, `None` for a delete that
    /// works.
    pub classified_delete_fails: Option<&'static str>,
}

/// What a pick records of where it is
/// ([`ProfilesPolicy::pick_place`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPlace {
    /// Second Life: `user` as its `User`, the position the client sent, no
    /// region.
    AsSent {
        /// What the pick's `User` reads: "Governor Linden" on every mainland
        /// parcel measured, the Governor's own and a group's sandbox alike.
        user: &'static str,
    },
    /// OpenSim: the parcel's name as its `User`, where the agent stands, the
    /// region.
    WhereTheAgentStands,
}

/// What a classified costs to list ([`ProfilesPolicy::listing_price`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListingPrice {
    /// The least a listing may be priced at; a listing under it is refused.
    pub minimum: u64,
    /// What a listing under [`minimum`](Self::minimum) is refused with.
    pub refusal: &'static str,
    /// Who the fee is said to be paid to.
    pub payee: &'static str,
}

/// What a classified records ([`ProfilesPolicy::classified_record`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassifiedRecord {
    /// Second Life: estate 1, no region or parcel name, the flags as sent and
    /// no expiry.
    SecondLife,
    /// OpenSim: the estate as sent, the region's and the parcel's names, an
    /// unrated classified rated PG, and an expiry.
    OpenSim,
}

/// When an account was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberSince {
    /// The year.
    pub year: u16,
    /// The month, 1 to 12.
    pub month: u8,
    /// The day of the month.
    pub day: u8,
}

impl MemberSince {
    /// The date as a UDP profile reply's `BornOn` writes it: `M/D/YYYY`.
    fn born_on(self) -> String {
        format!("{}/{}/{}", self.month, self.day, self.year)
    }

    /// The date as `AgentProfile`'s `member_since` writes it.
    fn llsd_date(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T00:00:00Z",
            self.year, self.month, self.day
        )
    }
}

/// What an account's profile holds when the grid starts
/// ([`AccountConfig::with_profile`](crate::AccountConfig::with_profile)).
///
/// A text left `None` was never written, which `AgentProfile` tells from an
/// empty one (`undef` against `""`); UDP cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSeed {
    /// When the account was made.
    pub member_since: MemberSince,
    /// The second-life about text.
    pub about_text: Option<String>,
    /// The first-life about text.
    pub fl_about_text: Option<String>,
    /// The profile's web page.
    pub home_page: Option<String>,
    /// The account's private notes, by the avatar they are about.
    pub notes: Vec<(AgentKey, String)>,
    /// Classifieds the account has listed, by id and name.
    pub classifieds: Vec<(ClassifiedKey, String)>,
}

impl Default for ProfileSeed {
    fn default() -> Self {
        Self {
            member_since: MemberSince {
                year: 2026,
                month: 1,
                day: 15,
            },
            about_text: None,
            fl_about_text: None,
            home_page: None,
            notes: Vec::new(),
            classifieds: Vec::new(),
        }
    }
}

/// One avatar's profile.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Profile {
    /// When the account was made, `None` for an NPC.
    member_since: Option<MemberSince>,
    /// The second-life about text, `None` where never written.
    about_text: Option<String>,
    /// The first-life about text, `None` where never written.
    fl_about_text: Option<String>,
    /// The profile's web page, `None` where never written.
    home_page: Option<String>,
    /// The second-life image.
    image_id: TextureKey,
    /// The first-life image.
    fl_image_id: TextureKey,
    /// Whether the profile may be shown in search.
    allow_publish: bool,
    /// Whether the profile is mature.
    mature: bool,
    /// The interests.
    interests: InterestsUpdate,
    /// The avatar's private notes, by the avatar they are about.
    notes: HashMap<AgentKey, String>,
}

impl Profile {
    /// A profile nobody wrote anything into, of an account made on
    /// `member_since`.
    fn blank(member_since: Option<MemberSince>) -> Self {
        Self {
            member_since,
            about_text: None,
            fl_about_text: None,
            home_page: None,
            image_id: TextureKey::from(Uuid::nil()),
            fl_image_id: TextureKey::from(Uuid::nil()),
            allow_publish: true,
            mature: false,
            interests: InterestsUpdate::default(),
            notes: HashMap::new(),
        }
    }
}

/// One classified as the grid keeps it: its record and the order it was
/// listed in.
#[derive(Debug, Clone, PartialEq)]
struct Classified {
    /// The record a `ClassifiedInfoReply` states.
    info: ClassifiedInfo,
}

/// Every avatar's profile, picks and classifieds.
#[derive(Debug, Default)]
pub(crate) struct ProfileStore {
    /// The profiles, by avatar.
    profiles: HashMap<AgentKey, Profile>,
    /// The picks, by pick, in the order they were made.
    picks: BTreeMap<PickKey, PickInfo>,
    /// The order the picks were made in.
    pick_order: Vec<PickKey>,
    /// The classifieds, by classified.
    classifieds: BTreeMap<ClassifiedKey, Classified>,
    /// The order the classifieds were listed in.
    classified_order: Vec<ClassifiedKey>,
    /// When each NPC whose profile was asked about was first seen, as
    /// OpenSim's NPC module states it.
    npc_born: HashMap<AgentKey, String>,
}

impl ProfileStore {
    /// Every classified, in the order they were listed.
    pub(crate) fn listed_classifieds(&self) -> Vec<ClassifiedInfo> {
        self.classified_order
            .iter()
            .filter_map(|id| self.classifieds.get(id))
            .map(|classified| classified.info.clone())
            .collect()
    }

    /// A store holding every account's seeded profile.
    pub(crate) fn with_accounts(accounts: &[crate::accounts::Account]) -> Self {
        let mut store = Self::default();
        for account in accounts {
            let seed = &account.config.profile;
            let mut profile = Profile::blank(Some(seed.member_since));
            profile.about_text.clone_from(&seed.about_text);
            profile.fl_about_text.clone_from(&seed.fl_about_text);
            profile.home_page.clone_from(&seed.home_page);
            profile.notes = seed.notes.iter().cloned().collect();
            let _previous = store.profiles.insert(account.agent_id, profile);
            for (classified_id, name) in &seed.classifieds {
                store.classified_order.push(*classified_id);
                let _earlier = store.classifieds.insert(
                    *classified_id,
                    Classified {
                        info: ClassifiedInfo {
                            classified_id: *classified_id,
                            creator_id: account.agent_id,
                            creation_date: 0,
                            expiration_date: 0,
                            category: sl_proto::ClassifiedCategory::from_u32(0),
                            name: name.clone(),
                            description: String::new(),
                            parcel_id: ParcelKey::from(Uuid::nil()),
                            parent_estate: 0,
                            snapshot_id: None,
                            sim_name: None,
                            pos_global: GlobalCoordinates::new(0.0, 0.0, 0.0),
                            parcel_name: String::new(),
                            classified_flags: 0,
                            price_for_listing: LindenAmount(0),
                        },
                    },
                );
            }
        }
        store
    }

    /// `agent`'s profile, made blank where it has none (an NPC's).
    fn profile_mut(&mut self, agent: AgentKey) -> &mut Profile {
        self.profiles
            .entry(agent)
            .or_insert_with(|| Profile::blank(None))
    }

    /// Sets the about text of an NPC's profile, as `osNpcSetProfileAbout`
    /// does.
    pub(crate) fn set_npc_about(&mut self, npc: AgentKey, about: String) {
        self.profile_mut(npc).about_text = Some(about);
    }

    /// Sets the picture of an NPC's profile, as `osNpcSetProfileImage` does.
    pub(crate) fn set_npc_image(&mut self, npc: AgentKey, image: TextureKey) {
        self.profile_mut(npc).image_id = image;
    }

    /// `target`'s picks, in the order they were made.
    fn picks_of(&self, target: AgentKey) -> Vec<AvatarPick> {
        self.pick_order
            .iter()
            .filter_map(|id| self.picks.get(id))
            .filter(|pick| pick.creator_id == target)
            .map(|pick| AvatarPick {
                pick_id: pick.pick_id,
                name: pick.name.clone(),
            })
            .collect()
    }

    /// `target`'s classifieds, in the order they were listed.
    fn classifieds_of(&self, target: AgentKey) -> Vec<AvatarClassified> {
        self.classified_order
            .iter()
            .filter_map(|id| self.classifieds.get(id))
            .filter(|classified| classified.info.creator_id == target)
            .map(|classified| AvatarClassified {
                classified_id: classified.info.classified_id,
                name: classified.info.name.clone(),
            })
            .collect()
    }

    /// Writes `update` into `agent`'s profile, as `AvatarPropertiesUpdate`
    /// does: every field, the texts written even where empty.
    fn update_properties(&mut self, agent: AgentKey, update: &ProfileUpdate) {
        let profile = self.profile_mut(agent);
        profile.about_text = Some(update.about_text.clone());
        profile.fl_about_text = Some(update.fl_about_text.clone());
        profile.home_page = Some(update.profile_url.clone());
        profile.image_id = update.image_id;
        profile.fl_image_id = update.fl_image_id;
        profile.allow_publish = update.allow_publish;
        profile.mature = update.mature_publish;
    }

    /// Writes an `AgentProfile` PUT by `writer` to `avatar`'s URL: the keys of
    /// the writer's own profile where it is its own, and its notes about the
    /// avatar either way. `hide_age` is taken and never kept, as Second Life
    /// never reads it back.
    fn write(&mut self, writer: AgentKey, avatar: AgentKey, write: AgentProfileWrite) {
        if let Some(notes) = write.notes {
            let _previous = self.profile_mut(writer).notes.insert(avatar, notes);
        }
        if writer != avatar {
            return;
        }
        let profile = self.profile_mut(writer);
        if let Some(about) = write.about_text {
            profile.about_text = Some(about);
        }
        if let Some(about) = write.fl_about_text {
            profile.fl_about_text = Some(about);
        }
        if let Some(home_page) = write.home_page {
            profile.home_page = Some(home_page);
        }
        if let Some(image) = write.image_id {
            profile.image_id = image;
        }
        if let Some(image) = write.fl_image_id {
            profile.fl_image_id = image;
        }
        if let Some(allow_publish) = write.allow_publish {
            profile.allow_publish = allow_publish;
        }
        if let Some(mature) = write.mature_profile {
            profile.mature = mature;
        }
    }
}

/// `text` cut to at most `limit` bytes, on a character boundary.
fn cut(text: &str, limit: Option<usize>) -> String {
    let Some(limit) = limit else {
        return text.to_owned();
    };
    if text.len() <= limit {
        return text.to_owned();
    }
    let end = (0..=limit)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);
    text.get(..end).unwrap_or_default().to_owned()
}

/// Whether `agent` is an account of the grid that is logged in.
async fn is_online(core: &GridCore, agent: AgentKey) -> bool {
    core.root_session_of(agent).await.is_some()
}

/// Whether `agent` is an avatar of the session's region that is no account:
/// a scripted or a fixture NPC.
fn is_npc(core: &GridCore, state: &SimState, agent: AgentKey) -> bool {
    core.account_by_agent(agent).is_none() && state.world.lock().resident(agent).is_some()
}

/// The UDP profile of the account `avatar`, as `policy` states it.
fn udp_properties(
    core: &GridCore,
    policy: &ProfilesPolicy,
    avatar: AgentKey,
    online: bool,
) -> Option<(AvatarProperties, AvatarInterests)> {
    let profile = core.profiles.lock().profiles.get(&avatar)?.clone();
    let mut flags = 0;
    if policy.publish_in_flags && profile.allow_publish {
        flags |= ALLOW_PUBLISH;
    }
    if profile.mature {
        flags |= MATURE_PUBLISH;
    }
    if online {
        flags |= ONLINE;
    }
    let text = |text: Option<&String>| cut(text.map_or("", String::as_str), policy.udp_text_limit);
    let properties = AvatarProperties {
        avatar_id: avatar,
        image_id: profile.image_id,
        fl_image_id: profile.fl_image_id,
        partner_id: None,
        about_text: text(profile.about_text.as_ref()),
        fl_about_text: text(profile.fl_about_text.as_ref()),
        born_on: profile
            .member_since
            .map_or_else(String::new, MemberSince::born_on),
        profile_url: profile.home_page.clone().unwrap_or_default(),
        charter_member: policy
            .caption
            .map_or_else(String::new, |caption| char::from(caption).to_string()),
        flags,
        hide_age: None,
        customer_type: None,
        online: None,
    };
    let interests = interests_of(avatar, &profile.interests);
    Some((properties, interests))
}

/// `interests` of `avatar` as a reply states them.
fn interests_of(avatar: AgentKey, interests: &InterestsUpdate) -> AvatarInterests {
    AvatarInterests {
        avatar_id: avatar,
        want_to_mask: interests.want_to_mask,
        want_to_text: interests.want_to_text.clone(),
        skills_mask: interests.skills_mask,
        skills_text: interests.skills_text.clone(),
        languages_text: interests.languages_text.clone(),
    }
}

/// The profile OpenSim states for the NPC `npc`: what a script set, the rest
/// its profile module's own words.
fn npc_properties(core: &GridCore, npc: AgentKey) -> (AvatarProperties, AvatarInterests) {
    let born = {
        let mut store = core.profiles.lock();
        store
            .npc_born
            .entry(npc)
            .or_insert_with(|| npc_born_text(core.wall.unix_seconds()))
            .clone()
    };
    let profile = core.profiles.lock().profiles.get(&npc).cloned();
    let profile = profile.as_ref();
    let properties = AvatarProperties {
        avatar_id: npc,
        image_id: profile.map_or_else(|| TextureKey::from(Uuid::nil()), |profile| profile.image_id),
        fl_image_id: TextureKey::from(Uuid::nil()),
        partner_id: None,
        about_text: profile
            .and_then(|profile| profile.about_text.clone())
            .unwrap_or_default(),
        fl_about_text: NPC_FIRST_LIFE.to_owned(),
        born_on: born,
        profile_url: String::new(),
        charter_member: NPC_CAPTION.to_owned(),
        flags: ONLINE,
        hide_age: None,
        customer_type: None,
        online: None,
    };
    let interests = AvatarInterests {
        avatar_id: npc,
        want_to_mask: 0,
        want_to_text: String::new(),
        skills_mask: 0,
        skills_text: NPC_SKILLS.to_owned(),
        languages_text: NPC_LANGUAGES.to_owned(),
    };
    (properties, interests)
}

/// A Unix time as OpenSim's NPC module writes when an NPC was made
/// (`DateTime.UtcNow.ToString()`, in the invariant culture's
/// `MM/dd/yyyy HH:mm:ss`); empty for a time out of range.
fn npc_born_text(unix: u64) -> String {
    i64::try_from(unix)
        .ok()
        .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
        .map_or_else(String::new, |at| {
            format!(
                "{:02}/{:02}/{:04} {:02}:{:02}:{:02}",
                u8::from(at.month()),
                at.day(),
                at.year(),
                at.hour(),
                at.minute(),
                at.second()
            )
        })
}

/// The account `avatar`'s profile as `AgentProfile` answers `reader`: its
/// online state only to itself, its chosen rating `0` to anybody else.
pub(crate) async fn agent_profile(
    core: &GridCore,
    shared: &SharedSim,
    reader: AgentKey,
    avatar: AgentKey,
) -> Option<AgentProfileAnswer> {
    let account = core.account_by_agent(avatar)?;
    let online = is_online(core, avatar).await;
    let names = shared
        .state
        .lock()
        .await
        .sim
        .display_name(avatar)
        .cloned()
        .and_then(|record| core.display_name_style.styled(record))?;
    let store = core.profiles.lock();
    let profile = store.profiles.get(&avatar)?;
    let picks = store
        .pick_order
        .iter()
        .filter_map(|id| store.picks.get(id))
        .filter(|pick| pick.creator_id == avatar)
        .map(|pick| AgentProfilePick {
            id: pick.pick_id,
            name: pick.name.clone(),
            description: pick.description.clone(),
            enabled: pick.enabled,
            parcel_id: pick.parcel_id,
            parcel_name: pick.original_name.clone(),
            region_name: pick
                .sim_name
                .as_ref()
                .map_or_else(String::new, ToString::to_string),
            pos_global: pick.pos_global,
            snapshot_id: pick.snapshot_id,
        })
        .collect();
    let ceiling = account.config.maturity_ceiling;
    Some(AgentProfileAnswer {
        names,
        member_since: profile
            .member_since
            .map_or_else(String::new, MemberSince::llsd_date),
        charter_member: core.profiles_policy.caption.map_or(0, i32::from),
        customer_type: account.config.package.clone(),
        about_text: profile.about_text.clone(),
        fl_about_text: profile.fl_about_text.clone(),
        home_page: profile.home_page.clone(),
        image_id: profile.image_id,
        fl_image_id: profile.fl_image_id,
        partner_id: None,
        notes: store
            .profiles
            .get(&reader)
            .and_then(|own| own.notes.get(&avatar).cloned()),
        picks,
        allow_publish: profile.allow_publish,
        mature_profile: profile.mature,
        identified: false,
        transacted: false,
        allowed_maturity: i32::from(ceiling.to_sim_access()),
        preferred_maturity: if reader == avatar {
            i32::from(
                account
                    .config
                    .preferred_maturity
                    .unwrap_or(ceiling)
                    .to_sim_access(),
            )
        } else {
            0
        },
        title: None,
        online: (reader == avatar).then_some(online),
    })
}

/// Takes an `AgentProfile` PUT.
pub(crate) fn agent_profile_write(
    core: &GridCore,
    writer: AgentKey,
    avatar: AgentKey,
    write: AgentProfileWrite,
) {
    core.profiles.lock().write(writer, avatar, write);
}

/// The per-session responder for profiles: answers what its client asks of
/// the grid's profiles, until the session closes or the grid shuts down.
pub(crate) async fn run_profiles_responder(core: Arc<GridCore>, shared: SharedSim) {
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
            Ok(event) => answer(&core, &shared, agent, event).await,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!("profiles responder missed {missed} events");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Answers one thing the client did.
async fn answer(core: &GridCore, shared: &SharedSim, agent: AgentKey, event: ServerEvent) {
    let policy = core.profiles_policy;
    match event {
        ServerEvent::RequestAvatarProperties { avatar_id } => {
            let online = is_online(core, avatar_id).await;
            shared
                .with_state(|state| send_profile(core, state, avatar_id, online, shared.now()))
                .await;
        }
        ServerEvent::UpdateAvatarProperties(update) => {
            core.profiles.lock().update_properties(agent, &update);
            if policy.edit_echoed {
                shared
                    .with_state(|state| send_profile(core, state, agent, true, shared.now()))
                    .await;
            }
        }
        ServerEvent::UpdateAvatarInterests(interests) => {
            core.profiles.lock().profile_mut(agent).interests = interests;
        }
        ServerEvent::UpdateAvatarNotes { target_id, notes } => {
            shared
                .with_state(|state| {
                    if is_npc(core, state, target_id) {
                        warn_on(
                            state.sim.send_agent_alert_message(
                                agent,
                                false,
                                &format!("/{OPENSIM_NO_NPC_NOTES}"),
                                shared.now(),
                            ),
                            "notes about an NPC",
                        );
                    } else {
                        let _previous = core
                            .profiles
                            .lock()
                            .profile_mut(agent)
                            .notes
                            .insert(target_id, notes);
                    }
                })
                .await;
        }
        ServerEvent::RequestAvatarNotes { target_id } => {
            let notes = core
                .profiles
                .lock()
                .profiles
                .get(&agent)
                .and_then(|profile| profile.notes.get(&target_id).cloned())
                .unwrap_or_default();
            shared
                .with_sim(|sim| {
                    warn_on(
                        sim.send_avatar_notes_reply(target_id, &notes, shared.now()),
                        "the notes",
                    );
                })
                .await;
        }
        ServerEvent::RequestAvatarPicks { target_id } => {
            let picks = core.profiles.lock().picks_of(target_id);
            shared
                .with_sim(|sim| {
                    warn_on(
                        sim.send_avatar_picks_reply(target_id, &picks, shared.now()),
                        "the picks",
                    );
                })
                .await;
        }
        ServerEvent::RequestPickInfo { pick_id, .. } => {
            let pick = core.profiles.lock().picks.get(&pick_id).cloned();
            if let Some(pick) = pick {
                shared
                    .with_sim(|sim| {
                        warn_on(sim.send_pick_info_reply(&pick, shared.now()), "a pick");
                    })
                    .await;
            }
        }
        ServerEvent::UpdatePick {
            top_pick, update, ..
        } => {
            let now = shared.now();
            shared
                .with_state(|state| update_pick(core, state, (agent, top_pick), &update, now))
                .await;
        }
        ServerEvent::DeletePick { pick_id } => {
            let picks = {
                let mut store = core.profiles.lock();
                let mine = store
                    .picks
                    .get(&pick_id)
                    .is_some_and(|pick| pick.creator_id == agent);
                if mine {
                    let _deleted = store.picks.remove(&pick_id);
                    store.pick_order.retain(|id| *id != pick_id);
                }
                store.picks_of(agent)
            };
            if policy.pick_delete_lists {
                shared
                    .with_sim(|sim| {
                        warn_on(
                            sim.send_avatar_picks_reply(agent, &picks, shared.now()),
                            "the picks",
                        );
                    })
                    .await;
            }
        }
        ServerEvent::RequestAvatarClassifieds { target_id } => {
            let classifieds = core.profiles.lock().classifieds_of(target_id);
            shared
                .with_sim(|sim| {
                    warn_on(
                        sim.send_avatar_classified_reply(target_id, &classifieds, shared.now()),
                        "the classifieds",
                    );
                })
                .await;
        }
        ServerEvent::RequestClassifiedInfo { classified_id } => {
            let info = core
                .profiles
                .lock()
                .classifieds
                .get(&classified_id)
                .map(|classified| classified.info.clone());
            if let Some(info) = info {
                shared
                    .with_sim(|sim| send_classified(policy, sim, &info, shared.now()))
                    .await;
            }
        }
        ServerEvent::UpdateClassified {
            update,
            parent_estate,
        } => {
            let now = shared.now();
            shared
                .with_state(|state| {
                    update_classified(core, state, agent, (&update, parent_estate), now);
                })
                .await;
        }
        ServerEvent::DeleteClassified { classified_id } => match policy.classified_delete_fails {
            Some(alert) => {
                shared
                    .with_sim(|sim| {
                        warn_on(
                            sim.send_agent_alert_message(agent, false, alert, shared.now()),
                            "a failed classified delete",
                        );
                    })
                    .await;
            }
            None => {
                let mut store = core.profiles.lock();
                let mine = store
                    .classifieds
                    .get(&classified_id)
                    .is_some_and(|classified| classified.info.creator_id == agent);
                if mine {
                    let _deleted = store.classifieds.remove(&classified_id);
                    store.classified_order.retain(|id| *id != classified_id);
                }
            }
        },
        ServerEvent::ProfileImageUploaded {
            image, new_asset, ..
        } => {
            let texture = TextureKey::from(new_asset.uuid());
            let mut store = core.profiles.lock();
            let profile = store.profile_mut(agent);
            match image {
                ProfileImage::SecondLife => profile.image_id = texture,
                ProfileImage::FirstLife => profile.fl_image_id = texture,
            }
            drop(store);
        }
        _other => {}
    }
}

/// Sends the profile of `avatar` — the properties and the interests, and the
/// groups where the grid sends them — or OpenSim's NPC profile for an NPC;
/// nothing for an avatar the grid does not know.
fn send_profile(
    core: &GridCore,
    state: &mut SimState,
    avatar: AgentKey,
    online: bool,
    now: Instant,
) {
    let policy = core.profiles_policy;
    if is_npc(core, state, avatar) {
        let (properties, interests) = npc_properties(core, avatar);
        warn_on(
            state.sim.send_avatar_properties_reply(&properties, now),
            "an NPC's profile",
        );
        warn_on(
            state.sim.send_avatar_interests_reply(&interests, now),
            "an NPC's interests",
        );
        return;
    }
    let Some((properties, interests)) = udp_properties(core, &policy, avatar, online) else {
        tracing::debug!("a profile was asked for of {avatar}, whom the grid does not know");
        return;
    };
    warn_on(
        state.sim.send_avatar_properties_reply(&properties, now),
        "a profile",
    );
    warn_on(
        state.sim.send_avatar_interests_reply(&interests, now),
        "the interests",
    );
    if policy.groups_in_reply {
        let groups: Vec<AvatarGroupMembership> = core
            .groups
            .lock()
            .profile_groups(avatar, &core.groups_policy);
        warn_on(
            state
                .sim
                .send_avatar_groups_reply(avatar, &groups, true, now),
            "the groups",
        );
    }
}

/// The parcel the agent of `state` stands on — its grid-wide id and its name,
/// a nil id and no name where it stands on none — and where the agent stands,
/// in global metres.
fn parcel_here(state: &SimState) -> (ParcelKey, String, GlobalCoordinates) {
    let at = crate::chat::agent_position(&state.sim);
    let (region_x, region_y) = state.identity.region_handle.global_coordinates();
    let global = GlobalCoordinates::new(
        f64::from(region_x) + f64::from(at.x),
        f64::from(region_y) + f64::from(at.y),
        f64::from(at.z),
    );
    let world = state.world.lock();
    let found = world.parcel_at(at.x, at.y).map(|parcel| {
        let parcel_id = world
            .listing_by_local_id(parcel.local_id)
            .map_or_else(|| ParcelKey::from(Uuid::nil()), |listing| listing.parcel_id);
        (parcel_id, parcel.name.clone())
    });
    drop(world);
    let (parcel_id, name) = found.unwrap_or_else(|| (ParcelKey::from(Uuid::nil()), String::new()));
    (parcel_id, name, global)
}

/// Makes or edits a pick of `agent`'s, and sends the owner's list and the
/// pick, as both grids do.
fn update_pick(
    core: &GridCore,
    state: &mut SimState,
    (agent, top_pick): (AgentKey, bool),
    update: &PickUpdate,
    now: Instant,
) {
    let policy = core.profiles_policy;
    let (parcel_id, parcel_name, here) = parcel_here(state);
    let region: Option<RegionName> = state.identity.sim_name.clone();
    let (user, pos_global, sim_name) = match policy.pick_place {
        PickPlace::AsSent { user } => (user.to_owned(), update.pos_global, None),
        PickPlace::WhereTheAgentStands => (parcel_name, here, region),
    };
    let pick = PickInfo {
        pick_id: update.pick_id,
        creator_id: agent,
        top_pick,
        parcel_id: update.parcel_id.unwrap_or(parcel_id),
        name: update.name.clone(),
        description: update.description.clone(),
        snapshot_id: update.snapshot_id,
        user,
        original_name: String::new(),
        sim_name,
        pos_global,
        sort_order: update.sort_order,
        enabled: update.enabled,
    };
    let picks = {
        let mut store = core.profiles.lock();
        if store.picks.insert(pick.pick_id, pick.clone()).is_none() {
            store.pick_order.push(pick.pick_id);
        }
        store.picks_of(agent)
    };
    warn_on(
        state.sim.send_avatar_picks_reply(agent, &picks, now),
        "the picks",
    );
    warn_on(state.sim.send_pick_info_reply(&pick, now), "a pick");
}

/// Sends a classified's record, and on a grid that tells them its click
/// counts.
fn send_classified(
    policy: ProfilesPolicy,
    sim: &mut SimSession,
    info: &ClassifiedInfo,
    now: Instant,
) {
    warn_on(sim.send_classified_info_reply(info, now), "a classified");
    if policy.classified_told {
        warn_on(
            sim.send_classified_click_through(
                &ClassifiedClickStats {
                    classified_id: info.classified_id,
                    teleport: 0,
                    map: 0,
                    profile: 0,
                    search: None,
                },
                now,
            ),
            "a classified's click counts",
        );
    }
}

/// Lists or edits a classified of `agent`'s: refused under the grid's
/// minimum price, charged on a new listing where the grid charges, and on a
/// grid that tells them its record and click counts sent back.
fn update_classified(
    core: &GridCore,
    state: &mut SimState,
    agent: AgentKey,
    (update, parent_estate): (&ClassifiedUpdate, u32),
    now: Instant,
) {
    let policy = core.profiles_policy;
    let price = update.price_for_listing.0;
    if let Some(listing) = policy.listing_price
        && price < listing.minimum
    {
        warn_on(
            state.sim.send_alert_message(listing.refusal, &[], &[], now),
            "a refused listing",
        );
        return;
    }
    let (parcel_id, parcel_name, _here) = parcel_here(state);
    let existing = core
        .profiles
        .lock()
        .classifieds
        .get(&update.classified_id)
        .map(|classified| classified.info.creation_date);
    let created = existing.unwrap_or_else(|| core.wall.unix_seconds_u32());
    let info = match policy.classified_record {
        ClassifiedRecord::SecondLife => ClassifiedInfo {
            classified_id: update.classified_id,
            creator_id: agent,
            creation_date: created,
            expiration_date: 0,
            category: update.category,
            name: update.name.clone(),
            description: update.description.clone(),
            parcel_id: update.parcel_id.unwrap_or(parcel_id),
            parent_estate: crate::social::ESTATE,
            snapshot_id: update.snapshot_id,
            sim_name: None,
            pos_global: update.pos_global,
            parcel_name: String::new(),
            classified_flags: update.classified_flags,
            price_for_listing: update.price_for_listing.clone(),
        },
        ClassifiedRecord::OpenSim => {
            let flags = opensim_rated(update.classified_flags);
            let now_secs = core.wall.unix_seconds_u32();
            let lasts = opensim_listing_secs(flags);
            ClassifiedInfo {
                classified_id: update.classified_id,
                creator_id: agent,
                // OpenSim's profiles service stamps both dates afresh on every
                // write.
                creation_date: now_secs,
                expiration_date: now_secs.saturating_add(lasts),
                category: update.category,
                name: update.name.clone(),
                description: update.description.clone(),
                parcel_id,
                parent_estate,
                snapshot_id: update.snapshot_id,
                sim_name: state.identity.sim_name.clone(),
                pos_global: update.pos_global,
                parcel_name,
                classified_flags: flags,
                price_for_listing: update.price_for_listing.clone(),
            }
        }
    };
    {
        let mut store = core.profiles.lock();
        if store
            .classifieds
            .insert(info.classified_id, Classified { info: info.clone() })
            .is_none()
        {
            store.classified_order.push(info.classified_id);
        }
    }
    if existing.is_none()
        && let Some(listing) = policy.listing_price
    {
        charge_listing(core, &mut state.sim, agent, price, listing.payee, now);
    }
    if policy.classified_told {
        send_classified(policy, &mut state.sim, &info, now);
    }
}

/// A classified's flags as OpenSim keeps them: one with no rating flag is
/// rated PG as it arrives (`LLClientView.HandleClassifiedInfoUpdate`).
const fn opensim_rated(flags: u8) -> u8 {
    if flags & OPENSIM_RATING_FLAGS == 0 {
        flags | OPENSIM_PG_FLAG
    } else {
        flags
    }
}

/// How long OpenSim lists a classified flagged `flags` for, in seconds.
const fn opensim_listing_secs(flags: u8) -> u32 {
    if flags == 2 {
        OPENSIM_SHORT_LISTING_SECS
    } else {
        OPENSIM_LONG_LISTING_SECS
    }
}

/// Charges `agent` `price` for a listing, told in two balance updates as
/// Second Life tells it.
fn charge_listing(
    core: &GridCore,
    sim: &mut SimSession,
    agent: AgentKey,
    price: u64,
    payee: &str,
    now: Instant,
) {
    core.ledger
        .lock()
        .charge(agent, i64::try_from(price).unwrap_or(i64::MAX));
    let paid = MoneyBalance {
        agent_id: agent,
        transaction_id: Uuid::nil(),
        success: true,
        balance: core.ledger.lock().stated(agent),
        square_meters_credit: LandArea(0),
        square_meters_committed: LandArea(0),
        description: format!("You paid {payee} L${price}."),
        transaction: Some(MoneyTransaction {
            transaction_type: CLASSIFIED_CHARGE_TRANSACTION,
            source: OwnerKey::Agent(agent),
            dest: OwnerKey::Agent(AgentKey::from(Uuid::nil())),
            amount: LindenAmount(price),
            item_description: String::new(),
        }),
    };
    for _twice in 0..2 {
        warn_on(sim.send_money_balance_reply(&paid, now), "a listing fee");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MemberSince, OPENSIM_LONG_LISTING_SECS, OPENSIM_SHORT_LISTING_SECS, ProfileStore, cut,
        npc_born_text, opensim_listing_secs, opensim_rated,
    };
    use pretty_assertions::assert_eq;
    use sl_proto::{AgentProfileWrite, ProfileUpdate};
    use sl_types::key::{AgentKey, TextureKey};
    use uuid::Uuid;

    /// An avatar of the tests.
    fn avatar(n: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(n))
    }

    /// A PUT to one's own URL writes the profile's keys and the notes; to
    /// another avatar's only the notes about it; `hide_age` is never kept.
    #[test]
    fn a_put_writes_what_its_url_names() {
        let (me, other) = (avatar(1), avatar(2));
        let mut store = ProfileStore::default();
        store.write(
            me,
            other,
            AgentProfileWrite {
                about_text: Some("not mine to write".to_owned()),
                notes: Some("a note".to_owned()),
                ..AgentProfileWrite::default()
            },
        );
        assert_eq!(
            store
                .profiles
                .get(&me)
                .and_then(|profile| profile.notes.get(&other)),
            Some(&"a note".to_owned())
        );
        assert_eq!(
            store
                .profiles
                .get(&other)
                .and_then(|profile| profile.about_text.clone()),
            None
        );
        assert_eq!(
            store
                .profiles
                .get(&me)
                .and_then(|profile| profile.about_text.clone()),
            None
        );
        store.write(
            me,
            me,
            AgentProfileWrite {
                about_text: Some("mine".to_owned()),
                hide_age: Some(true),
                ..AgentProfileWrite::default()
            },
        );
        assert_eq!(
            store
                .profiles
                .get(&me)
                .and_then(|profile| profile.about_text.clone()),
            Some("mine".to_owned())
        );
    }

    /// An edit over UDP writes every field, an empty text as written rather
    /// than never written.
    #[test]
    fn a_udp_edit_writes_every_field() {
        let me = avatar(1);
        let mut store = ProfileStore::default();
        store.update_properties(
            me,
            &ProfileUpdate {
                about_text: String::new(),
                fl_image_id: TextureKey::from(Uuid::from_u128(9)),
                allow_publish: false,
                ..ProfileUpdate::default()
            },
        );
        let profile = store.profiles.get(&me);
        assert_eq!(
            profile.and_then(|profile| profile.about_text.clone()),
            Some(String::new())
        );
        assert_eq!(
            profile.map(|profile| profile.fl_image_id),
            Some(TextureKey::from(Uuid::from_u128(9)))
        );
        assert_eq!(profile.map(|profile| profile.allow_publish), Some(false));
    }

    /// OpenSim rates an unrated classified PG and keeps a rating it was
    /// given, and lists one flagged `2` for a week, any other for a year.
    #[test]
    fn opensim_rates_and_dates_a_classified() {
        assert_eq!(opensim_rated(0), 0x4);
        assert_eq!(opensim_rated(0x2), 0x2);
        assert_eq!(opensim_rated(0x8), 0x8);
        assert_eq!(opensim_rated(0x20), 0x24);
        assert_eq!(opensim_listing_secs(0x2), OPENSIM_SHORT_LISTING_SECS);
        assert_eq!(opensim_listing_secs(0x4), OPENSIM_LONG_LISTING_SECS);
    }

    /// A text is cut on a character boundary, never inside one.
    #[test]
    fn a_text_is_cut_on_a_character_boundary() {
        assert_eq!(cut("abcdef", Some(4)), "abcd");
        assert_eq!(cut("abc", Some(4)), "abc");
        assert_eq!(cut("aé", Some(2)), "a");
        assert_eq!(cut("abcdef", None), "abcdef");
    }

    /// A member date reads as each road writes it.
    #[test]
    fn a_member_date_reads_as_each_road_writes_it() {
        let since = MemberSince {
            year: 2026,
            month: 1,
            day: 15,
        };
        assert_eq!(since.born_on(), "1/15/2026");
        assert_eq!(since.llsd_date(), "2026-01-15T00:00:00Z");
    }

    /// An NPC's creation is written as OpenSim's NPC module writes it.
    #[test]
    fn an_npcs_creation_reads_as_opensim_writes_it() {
        assert_eq!(npc_born_text(1_765_031_045), "12/06/2025 14:24:05");
    }
}
