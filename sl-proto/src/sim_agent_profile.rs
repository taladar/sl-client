//! The simulator side of the `AgentProfile` capability: the GET a viewer reads
//! a whole profile with and the PUT it writes one with, the inverse of the
//! client's `profile_caps`.
//!
//! The URL names the avatar: `{cap}/{avatar}`. A GET reads that avatar's
//! profile, as one map of every key; a PUT of the agent's own id writes its
//! profile, and a PUT of another avatar's id writes the agent's notes about
//! it. [`SimCaps::dispatch`](crate::SimCaps::dispatch) reads the request into a
//! [`CapsDispatch::AgentProfileRead`](crate::CapsDispatch::AgentProfileRead) or
//! [`CapsDispatch::AgentProfileWrite`](crate::CapsDispatch::AgentProfileWrite),
//! because a profile is the driver's to keep, and the driver answers with
//! [`agent_profile_response`] or [`agent_profile_written_response`].
//!
//! Shapes as Second Life answers them (`profiles`, 2026-10-15,
//! `book/src/gridspec/profiles.md`): a text the avatar never wrote is `undef`,
//! the partner is a *string*, `groups` is empty however many groups the avatar
//! is in, `online` is there only where the reader may see it, and `hide_age`
//! never is; a PUT answers `200` and an LLSD `undef`.

use sl_types::key::{AgentKey, ParcelKey, TextureKey};
use sl_types::map::GlobalCoordinates;
use sl_wire::{DisplayName, Llsd};
use uuid::Uuid;

use crate::PickKey;
use crate::session::llsd_map;
use crate::sim_caps::CapsResponse;

/// The LLSD-XML body of a data-less `200` (`<llsd><undef /></llsd>`), which
/// Second Life answers every `AgentProfile` PUT with.
const UNDEF_BODY: &str = "<llsd><undef /></llsd>";

/// How many metres of a global coordinate one region spans.
const REGION_WIDTH_M: f64 = 256.0;

/// One avatar's profile as an `AgentProfile` GET answers it.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one key of the answer, as Second Life states it"
)]
#[derive(Debug, Clone, PartialEq)]
pub struct AgentProfileAnswer {
    /// The avatar's names as the people service states them: the user name,
    /// the display name, the legacy names, whether the display name is the
    /// default and when it may next change.
    pub names: DisplayName,
    /// When the account was made, as an LLSD date (`2026-01-15T00:00:00Z`).
    pub member_since: String,
    /// The account's caption index (`charter_member`), which UDP carries as
    /// one byte.
    pub charter_member: i32,
    /// The account's package (`customer_type`), `"Base"` for a free account.
    pub customer_type: String,
    /// The second-life about text; `None` where the avatar never wrote one
    /// (`undef`).
    pub about_text: Option<String>,
    /// The first-life about text; `None` where never written.
    pub fl_about_text: Option<String>,
    /// The profile's web page; `None` where never written.
    pub home_page: Option<String>,
    /// The second-life image.
    pub image_id: TextureKey,
    /// The first-life image.
    pub fl_image_id: TextureKey,
    /// The partner, `None` for nobody (written as the nil id, as a string).
    pub partner_id: Option<AgentKey>,
    /// The reader's private notes about the avatar; `None` where the reader
    /// never wrote any.
    pub notes: Option<String>,
    /// The avatar's picks.
    pub picks: Vec<AgentProfilePick>,
    /// Whether the profile may be shown in search (`allow_publish`).
    pub allow_publish: bool,
    /// Whether the profile is mature (`mature_profile`).
    pub mature_profile: bool,
    /// Whether payment information is on file (`identified`).
    pub identified: bool,
    /// Whether the account has used payment information (`transacted`).
    pub transacted: bool,
    /// The highest content rating the account may see, in the access codes
    /// (`13`, `21`, `42`).
    pub allowed_maturity: i32,
    /// The content rating the account chose; Second Life states `0` to
    /// anybody but the account itself.
    pub preferred_maturity: i32,
    /// The account's title; `None` where it has none (`undef`).
    pub title: Option<String>,
    /// Whether the avatar is online, `None` where the reader may not know
    /// (the key is left out).
    pub online: Option<bool>,
}

/// One pick as the `picks` array of an `AgentProfile` answer lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentProfilePick {
    /// The pick.
    pub id: PickKey,
    /// The pick's name.
    pub name: String,
    /// The pick's description.
    pub description: String,
    /// Whether the pick is shown.
    pub enabled: bool,
    /// The parcel the pick is of.
    pub parcel_id: ParcelKey,
    /// The parcel's name as the pick keeps it.
    pub parcel_name: String,
    /// The region's name as the pick keeps it, empty where it keeps none.
    pub region_name: String,
    /// Where the pick is, in global metres.
    pub pos_global: GlobalCoordinates,
    /// The pick's picture, `None` for none (written as the nil id).
    pub snapshot_id: Option<TextureKey>,
}

/// What an `AgentProfile` PUT writes: each key it carries, `None` for the
/// keys it leaves alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentProfileWrite {
    /// The second-life about text (`sl_about_text`).
    pub about_text: Option<String>,
    /// The first-life about text (`fl_about_text`).
    pub fl_about_text: Option<String>,
    /// The second-life image (`sl_image_id`).
    pub image_id: Option<TextureKey>,
    /// The first-life image (`fl_image_id`).
    pub fl_image_id: Option<TextureKey>,
    /// Whether the profile may be shown in search (`allow_publish`).
    pub allow_publish: Option<bool>,
    /// Whether the profile is mature (`mature_profile`).
    pub mature_profile: Option<bool>,
    /// The profile's web page (`home_page`).
    pub home_page: Option<String>,
    /// Whether the account's age is hidden (`hide_age`).
    pub hide_age: Option<bool>,
    /// The writer's private notes about the avatar the URL names (`notes`).
    pub notes: Option<String>,
}

/// An LLSD string, or `undef` for none.
fn text_or_undef(text: Option<&String>) -> Llsd {
    text.map_or(Llsd::Undef, |text| Llsd::String(text.clone()))
}

/// One pick as an `AgentProfile` answer lists it: its global position split
/// into the region it falls in and the place in that region, and a SLURL of
/// it.
fn pick_entry(pick: &AgentProfilePick) -> Llsd {
    let (x, y, z) = (
        pick.pos_global.x(),
        pick.pos_global.y(),
        pick.pos_global.z(),
    );
    let grid_x = (x / REGION_WIDTH_M).floor();
    let grid_y = (y / REGION_WIDTH_M).floor();
    let region_x = grid_x.mul_add(-REGION_WIDTH_M, x);
    let region_y = grid_y.mul_add(-REGION_WIDTH_M, y);
    let slurl = format!(
        "https://maps.secondlife.com/secondlife/{}/{}/{}/{}",
        pick.region_name.replace(' ', "%20"),
        region_x.round(),
        region_y.round(),
        z.round()
    );
    llsd_map(vec![
        ("id", Llsd::Uuid(pick.id.uuid())),
        ("name", Llsd::String(pick.name.clone())),
        ("description", Llsd::String(pick.description.clone())),
        ("enabled", Llsd::Boolean(pick.enabled)),
        ("parcel_id", Llsd::Uuid(pick.parcel_id.uuid())),
        ("parcel_name", Llsd::String(pick.parcel_name.clone())),
        ("region_name", Llsd::String(pick.region_name.clone())),
        ("grid_x", Llsd::Real(grid_x)),
        ("grid_y", Llsd::Real(grid_y)),
        ("region_x", Llsd::Real(region_x)),
        ("region_y", Llsd::Real(region_y)),
        ("region_z", Llsd::Real(z)),
        ("slurl", Llsd::String(slurl)),
        (
            "snapshot_id",
            Llsd::Uuid(pick.snapshot_id.map_or_else(Uuid::nil, |id| id.uuid())),
        ),
    ])
}

/// `answer` as the LLSD map an `AgentProfile` GET answers with.
#[must_use]
pub fn agent_profile_answer_llsd(answer: &AgentProfileAnswer) -> Llsd {
    let names = &answer.names;
    let mut entries = vec![
        ("id", Llsd::Uuid(names.id.uuid())),
        ("username", Llsd::String(names.username.clone())),
        ("display_name", Llsd::String(names.display_name.clone())),
        (
            "legacy_first_name",
            Llsd::String(names.legacy_first_name.clone()),
        ),
        (
            "legacy_last_name",
            Llsd::String(names.legacy_last_name.clone()),
        ),
        (
            "is_display_name_default",
            Llsd::Boolean(names.is_display_name_default),
        ),
        (
            "display_name_next_update",
            Llsd::Date(names.display_name_next_update.clone()),
        ),
        ("member_since", Llsd::Date(answer.member_since.clone())),
        ("charter_member", Llsd::Integer(answer.charter_member)),
        ("customer_type", Llsd::String(answer.customer_type.clone())),
        ("sl_about_text", text_or_undef(answer.about_text.as_ref())),
        (
            "fl_about_text",
            text_or_undef(answer.fl_about_text.as_ref()),
        ),
        ("home_page", text_or_undef(answer.home_page.as_ref())),
        ("sl_image_id", Llsd::Uuid(answer.image_id.uuid())),
        ("fl_image_id", Llsd::Uuid(answer.fl_image_id.uuid())),
        (
            "partner_id",
            Llsd::String(
                answer
                    .partner_id
                    .map_or_else(Uuid::nil, |partner| partner.uuid())
                    .to_string(),
            ),
        ),
        ("notes", text_or_undef(answer.notes.as_ref())),
        (
            "picks",
            Llsd::Array(answer.picks.iter().map(pick_entry).collect()),
        ),
        // Second Life lists none here, however many groups the avatar is in:
        // `AvatarGroupsReply` is where they are.
        ("groups", Llsd::Array(Vec::new())),
        ("allow_publish", Llsd::Boolean(answer.allow_publish)),
        ("mature_profile", Llsd::Boolean(answer.mature_profile)),
        ("identified", Llsd::Boolean(answer.identified)),
        ("transacted", Llsd::Boolean(answer.transacted)),
        ("allowed_maturity", Llsd::Integer(answer.allowed_maturity)),
        (
            "preferred_maturity",
            Llsd::Integer(answer.preferred_maturity),
        ),
        ("title", text_or_undef(answer.title.as_ref())),
    ];
    if let Some(online) = answer.online {
        entries.push(("online", Llsd::Boolean(online)));
    }
    llsd_map(entries)
}

/// The answer to a [`CapsDispatch::AgentProfileRead`](crate::CapsDispatch):
/// `200` and the profile.
#[must_use]
pub fn agent_profile_response(answer: &AgentProfileAnswer) -> CapsResponse {
    CapsResponse::llsd_xml_status(200, agent_profile_answer_llsd(answer).to_llsd_xml())
}

/// The answer to a [`CapsDispatch::AgentProfileWrite`](crate::CapsDispatch)
/// the driver took: `200` and an LLSD `undef`, as Second Life answers every
/// PUT, even one of a key it does not keep.
#[must_use]
pub fn agent_profile_written_response() -> CapsResponse {
    CapsResponse::llsd_xml_status(200, UNDEF_BODY.to_owned())
}

/// A text an `AgentProfile` PUT carries under `key`.
fn put_text(body: &Llsd, key: &str) -> Option<String> {
    body.get(key).and_then(Llsd::as_str).map(str::to_owned)
}

/// An image an `AgentProfile` PUT carries under `key`, as an LLSD uuid or a
/// string.
fn put_image(body: &Llsd, key: &str) -> Option<TextureKey> {
    match body.get(key)? {
        Llsd::Uuid(id) => Some(TextureKey::from(*id)),
        Llsd::String(text) => Uuid::parse_str(text).ok().map(TextureKey::from),
        _ => None,
    }
}

/// The answer to a [`CapsDispatch::AgentProfileRead`](crate::CapsDispatch)
/// of an avatar the driver keeps no profile of: `404`, as a URL that names
/// nobody.
#[must_use]
pub const fn agent_profile_unknown_response() -> CapsResponse {
    CapsResponse::not_found()
}

/// What an `AgentProfile` PUT body writes; `None` where it is not a map.
#[must_use]
pub fn parse_agent_profile_write(body: &Llsd) -> Option<AgentProfileWrite> {
    if !matches!(body, Llsd::Map(_)) {
        return None;
    }
    let flag = |key: &str| body.get(key).and_then(Llsd::as_bool);
    Some(AgentProfileWrite {
        about_text: put_text(body, "sl_about_text"),
        fl_about_text: put_text(body, "fl_about_text"),
        image_id: put_image(body, "sl_image_id"),
        fl_image_id: put_image(body, "fl_image_id"),
        allow_publish: flag("allow_publish"),
        mature_profile: flag("mature_profile"),
        home_page: put_text(body, "home_page"),
        hide_age: flag("hide_age"),
        notes: put_text(body, "notes"),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        AgentProfileAnswer, AgentProfilePick, AgentProfileWrite, agent_profile_answer_llsd,
        parse_agent_profile_write,
    };
    use crate::types::ProfileUpdate;
    use crate::{Event, PickKey};
    use pretty_assertions::assert_eq;
    use sl_types::key::{AgentKey, ParcelKey, TextureKey};
    use sl_types::map::GlobalCoordinates;
    use sl_wire::{DisplayName, Llsd};
    use uuid::Uuid;

    /// A profile of an avatar that wrote nothing, read by somebody else.
    fn stranger() -> AgentProfileAnswer {
        AgentProfileAnswer {
            names: DisplayName {
                id: AgentKey::from(Uuid::from_u128(7)),
                username: "quill.tester".to_owned(),
                display_name: "Quill Tester".to_owned(),
                legacy_first_name: "Quill".to_owned(),
                legacy_last_name: "Tester".to_owned(),
                is_display_name_default: true,
                display_name_expires: String::new(),
                display_name_next_update: "2099-01-01T00:00:00Z".to_owned(),
                missing: false,
            },
            member_since: "2026-01-15T00:00:00Z".to_owned(),
            charter_member: 1,
            customer_type: "Base".to_owned(),
            about_text: None,
            fl_about_text: None,
            home_page: None,
            image_id: TextureKey::from(Uuid::nil()),
            fl_image_id: TextureKey::from(Uuid::nil()),
            partner_id: None,
            notes: Some(String::new()),
            picks: Vec::new(),
            allow_publish: true,
            mature_profile: false,
            identified: false,
            transacted: false,
            allowed_maturity: 42,
            preferred_maturity: 0,
            title: None,
            online: None,
        }
    }

    /// The answer has Second Life's keys and types: texts never written are
    /// `undef`, the partner a string, `groups` empty, and no `online` or
    /// `hide_age` for a stranger.
    #[test]
    fn a_strangers_profile_has_the_keys_second_life_answers() -> Result<(), String> {
        let llsd = agent_profile_answer_llsd(&stranger());
        let Llsd::Map(map) = &llsd else {
            return Err("the answer is not a map".to_owned());
        };
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "allow_publish",
                "allowed_maturity",
                "charter_member",
                "customer_type",
                "display_name",
                "display_name_next_update",
                "fl_about_text",
                "fl_image_id",
                "groups",
                "home_page",
                "id",
                "identified",
                "is_display_name_default",
                "legacy_first_name",
                "legacy_last_name",
                "mature_profile",
                "member_since",
                "notes",
                "partner_id",
                "picks",
                "preferred_maturity",
                "sl_about_text",
                "sl_image_id",
                "title",
                "transacted",
                "username",
            ]
        );
        assert_eq!(map.get("sl_about_text"), Some(&Llsd::Undef));
        assert_eq!(
            map.get("partner_id"),
            Some(&Llsd::String(Uuid::nil().to_string()))
        );
        assert_eq!(map.get("groups"), Some(&Llsd::Array(Vec::new())));
        Ok(())
    }

    /// An answer that names `online` lists it.
    #[test]
    fn an_own_profile_states_online() {
        let llsd = agent_profile_answer_llsd(&AgentProfileAnswer {
            online: Some(true),
            ..stranger()
        });
        assert_eq!(llsd.get("online"), Some(&Llsd::Boolean(true)));
    }

    /// What the server writes the client reads back as the same profile:
    /// the texts, the caption as one byte, the date as `M/D/YYYY`, a pick by
    /// its id and name, and the notes.
    #[test]
    fn the_client_reads_the_answer_back() -> Result<(), String> {
        let pick = PickKey::from(Uuid::from_u128(9));
        let answer = AgentProfileAnswer {
            about_text: Some("about".to_owned()),
            notes: Some("a note".to_owned()),
            online: Some(false),
            picks: vec![AgentProfilePick {
                id: pick,
                name: "a pick".to_owned(),
                description: "described".to_owned(),
                enabled: true,
                parcel_id: ParcelKey::from(Uuid::from_u128(3)),
                parcel_name: String::new(),
                region_name: String::new(),
                pos_global: GlobalCoordinates::new(256_128.0, 256_064.0, 25.0),
                snapshot_id: None,
            }],
            ..stranger()
        };
        let body = agent_profile_answer_llsd(&answer).to_llsd_xml();
        let parsed = sl_wire::parse_llsd_xml(&body).map_err(|error| error.to_string())?;
        let events = crate::session::agent_profile_events(&parsed)
            .ok_or_else(|| "the client read no profile".to_owned())?;
        let Some(Event::AvatarProperties(props)) = events.first() else {
            return Err(format!("no profile first: {events:?}"));
        };
        assert_eq!(props.about_text, "about");
        assert_eq!(props.charter_member, "\u{1}");
        assert_eq!(props.born_on, "1/15/2026");
        assert!(events.iter().any(|event| matches!(
            event,
            Event::AvatarPicks { picks, .. } if picks.first().is_some_and(|listed| listed.pick_id == pick)
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            Event::AvatarNotes { notes, .. } if notes == "a note"
        )));
        Ok(())
    }

    /// A pick's global position is split into the region and the place in
    /// it.
    #[test]
    fn a_pick_names_its_region_and_place() -> Result<(), String> {
        let entry = super::pick_entry(&AgentProfilePick {
            id: PickKey::from(Uuid::from_u128(9)),
            name: String::new(),
            description: String::new(),
            enabled: true,
            parcel_id: ParcelKey::from(Uuid::nil()),
            parcel_name: String::new(),
            region_name: "Fake Region".to_owned(),
            pos_global: GlobalCoordinates::new(256_128.0, 256_064.0, 25.0),
            snapshot_id: None,
        });
        assert_eq!(entry.get("grid_x"), Some(&Llsd::Real(1000.0)));
        assert_eq!(entry.get("region_x"), Some(&Llsd::Real(128.0)));
        assert_eq!(entry.get("region_y"), Some(&Llsd::Real(64.0)));
        assert_eq!(
            entry.get("slurl").and_then(Llsd::as_str),
            Some("https://maps.secondlife.com/secondlife/Fake%20Region/128/64/25")
        );
        Ok(())
    }

    /// The client's own PUT bodies read back as the keys they carry.
    #[test]
    fn the_clients_put_bodies_parse() -> Result<(), String> {
        let update = ProfileUpdate {
            about_text: "about".to_owned(),
            hide_age: Some(true),
            ..ProfileUpdate::default()
        };
        let body = sl_wire::parse_llsd_xml(&crate::agent_profile_put_body(&update))
            .map_err(|error| error.to_string())?;
        let write = parse_agent_profile_write(&body).ok_or_else(|| "not a map".to_owned())?;
        assert_eq!(write.about_text.as_deref(), Some("about"));
        assert_eq!(write.hide_age, Some(true));
        assert_eq!(write.notes, None);
        let notes = sl_wire::parse_llsd_xml(&crate::agent_profile_notes_body("noted"))
            .map_err(|error| error.to_string())?;
        assert_eq!(
            parse_agent_profile_write(&notes),
            Some(AgentProfileWrite {
                notes: Some("noted".to_owned()),
                ..AgentProfileWrite::default()
            })
        );
        assert_eq!(parse_agent_profile_write(&Llsd::Undef), None);
        Ok(())
    }
}
