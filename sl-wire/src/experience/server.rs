//! Server side: experience cap request parsers and response builders.

use super::{
    ExperienceInfo, ExperiencePermission, ExperienceUpdate, RegionExperienceLists, llsd_uuid,
    parse_region_experiences,
};
use crate::WireError;
use crate::llsd::{Llsd, LlsdError, parse_llsd_xml};
use crate::url::{percent_decode, query_param, url_query};
use sl_types::key::{ExperienceKey, GroupKey};
use std::collections::HashMap;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Server side — the inverse of the request builders / response parsers above.
//
// A grid's experience service parses the URL/body a viewer sends (the request
// parsers) and serializes the replies the viewer's response parsers above
// decode (the response builders). Each is the exact inverse of its client-side
// counterpart, so a request round-trips builder → parser and a reply round-trips
// builder → parser.
// ---------------------------------------------------------------------------

/// Parses the [`experience_info_query`](crate::experience_info_query) URL suffix back into the requested ids
/// (every `public_id` query parameter).
///
/// A suffix with no query string asks about nothing and yields an empty list;
/// a `public_id` that is not a UUID is refused rather than skipped, so a
/// request this endpoint cannot read is reported instead of being answered
/// with "none of those experiences exist".
///
/// # Errors
///
/// Returns [`WireError::InvalidUuid`] for a `public_id` that does not parse.
pub fn parse_experience_info_query(suffix: &str) -> Result<Vec<ExperienceKey>, WireError> {
    let Some(query) = url_query(suffix) else {
        return Ok(Vec::new());
    };
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(key, _value)| *key == "public_id")
        .map(|(_key, value)| {
            Uuid::parse_str(value)
                .map(ExperienceKey::from)
                .map_err(|_error| WireError::InvalidUuid {
                    field: "public_id".into(),
                    value: value.to_owned(),
                })
        })
        .collect()
}

/// Parses the [`find_experience_query`](crate::find_experience_query) URL suffix back into its
/// `(search text, page)` pair (the text percent-decoded), or `None` if it does
/// not match.
#[must_use]
pub fn parse_find_experience_query(suffix: &str) -> Option<(String, i32)> {
    let query = url_query(suffix)?;
    let page = query_param(query, "page")?.parse::<i32>().ok()?;
    let text = query_param(query, "query")?;
    Some((percent_decode(text), page))
}

/// Parses the bare-UUID query form (`?<id>`) shared by
/// [`group_experiences_query`] and [`forget_experience_query`].
fn parse_bare_uuid_query(suffix: &str) -> Option<Uuid> {
    Uuid::parse_str(url_query(suffix)?).ok()
}

/// Parses the [`group_experiences_query`](crate::group_experiences_query) URL suffix back into its group id
/// (`?<group_id>`), or `None` if it does not match.
#[must_use]
pub fn parse_group_experiences_query(suffix: &str) -> Option<Uuid> {
    parse_bare_uuid_query(suffix)
}

/// Parses the [`forget_experience_query`](crate::forget_experience_query) URL suffix back into its experience id
/// (the `Forget` DELETE target, `?<experience_id>`), or `None` if it does not
/// match.
#[must_use]
pub fn parse_forget_experience_query(suffix: &str) -> Option<ExperienceKey> {
    parse_bare_uuid_query(suffix).map(ExperienceKey::from)
}

/// Parses the [`experience_id_query`](crate::experience_id_query) URL suffix back into its experience id
/// (`?experience_id=<id>`), or `None` if it does not match.
#[must_use]
pub fn parse_experience_id_query(suffix: &str) -> Option<ExperienceKey> {
    let query = url_query(suffix)?;
    Uuid::parse_str(query_param(query, "experience_id")?)
        .ok()
        .map(ExperienceKey::from)
}

/// Parses the [`experience_query`](crate::experience_query) URL suffix back into
/// its `(parcel id, experience ids)` pair, or `None` if it carries no
/// `parcelid`. An absent `experiences` parameter is an empty list — a viewer
/// with nothing injected has nothing to ask about — and an id in it that will
/// not parse is skipped.
#[must_use]
pub fn parse_experience_query(suffix: &str) -> Option<(i32, Vec<ExperienceKey>)> {
    let query = url_query(suffix)?;
    let parcel_id = query_param(query, "parcelid")?.parse::<i32>().ok()?;
    let experiences = query_param(query, "experiences")
        .map(|list| {
            list.split(',')
                .filter_map(|id| Uuid::parse_str(id).ok())
                .map(ExperienceKey::from)
                .collect()
        })
        .unwrap_or_default();
    Some((parcel_id, experiences))
}

/// Parses an `ExperiencePreferences` PUT body
/// (`{ "<id>": { "permission": "Allow"|"Block" } }`) back into its
/// `(experience id, permission)` pair — the inverse of
/// [`build_set_experience_permission_request`](crate::build_set_experience_permission_request).
///
/// # Errors
///
/// Returns a [`WireError`] if the body is not well-formed XML, is not a map,
/// holds no entry, keys that entry by something other than an experience id, or
/// carries no readable `permission` — each named, where the body used to decode
/// to a bare "not that" the handler could only answer `400` to.
pub fn parse_set_experience_permission_request(
    xml: &str,
) -> Result<(ExperienceKey, ExperiencePermission), WireError> {
    let root = parse_llsd_xml(xml)?;
    let map = root.as_map().ok_or_else(|| LlsdError::MalformedField {
        field: "experience preferences".into(),
        value: root.kind().to_owned(),
    })?;
    let (key, value) = map.iter().next().ok_or_else(|| LlsdError::MissingField {
        field: "experience preferences".into(),
    })?;
    let id = Uuid::parse_str(key).map_err(|_error| WireError::InvalidUuid {
        field: "experience preferences".into(),
        value: key.clone(),
    })?;
    let raw = value.require_str("permission", "permission")?;
    let permission =
        ExperiencePermission::from_wire(raw).ok_or_else(|| WireError::InvalidScalar {
            field: "permission".into(),
            value: raw.to_owned(),
        })?;
    Ok((ExperienceKey::from(id), permission))
}

/// Parses an `UpdateExperience` POST body back into an [`ExperienceUpdate`] — the
/// inverse of [`build_update_experience_request`](crate::build_update_experience_request). Missing fields take their
/// defaults, mirroring the lenient decoding elsewhere in this module.
///
/// # Errors
///
/// Returns a [`LlsdError::MalformedField`] if the body is not well-formed XML or
/// a present field has the wrong LLSD kind.
pub fn parse_update_experience_request(xml: &str) -> Result<ExperienceUpdate, WireError> {
    let root = parse_llsd_xml(xml).map_err(|error| LlsdError::MalformedField {
        field: "UpdateExperience".into(),
        value: error.to_string(),
    })?;
    let string = |key: &'static str| -> Result<String, WireError> {
        Ok(root.field_str(key, key)?.unwrap_or_default().to_owned())
    };
    Ok(ExperienceUpdate {
        public_id: ExperienceKey::from(
            root.get("public_id")
                .and_then(llsd_uuid)
                .unwrap_or_default(),
        ),
        name: string("name")?,
        description: string("description")?,
        maturity: root.field_i32("maturity", "maturity")?.unwrap_or(0),
        properties: root.field_i32("properties", "properties")?.unwrap_or(0),
        slurl: super::ExperienceLocation::from_wire("slurl", &string("slurl")?)?,
        extended_metadata: string("extended_metadata")?,
        group: root
            .get("group_id")
            .and_then(llsd_uuid)
            .filter(|id| !id.is_nil())
            .map(GroupKey::from),
    })
}

/// Parses a `RegionExperiences` POST body back into its
/// `{ allowed, blocked, trusted }` id lists — the inverse of
/// [`build_region_experiences_request`](crate::build_region_experiences_request). (The body and reply share a shape, so
/// this delegates to [`parse_region_experiences`].)
///
/// The reference's POST carries no `default` key, so the decoded
/// [`RegionExperienceLists::default_experience`] is normally [`None`]; a body
/// that does name one is decoded rather than rejected, and it is the region's
/// business whether to honour it.
///
/// # Errors
///
/// Returns a [`LlsdError::MalformedField`] if the body is not well-formed XML or
/// a present `allowed`/`blocked`/`trusted` field has the wrong LLSD kind.
pub fn parse_region_experiences_request(xml: &str) -> Result<RegionExperienceLists, WireError> {
    let root = parse_llsd_xml(xml).map_err(|error| LlsdError::MalformedField {
        field: "RegionExperiences".into(),
        value: error.to_string(),
    })?;
    parse_region_experiences(&root)
}

/// Builds an array-of-UUIDs LLSD value from experience ids.
fn uuid_array_llsd(ids: &[ExperienceKey]) -> Llsd {
    Llsd::Array(ids.iter().map(|id| Llsd::Uuid(id.uuid())).collect())
}

/// An id list as Second Life writes it in the preference and region replies:
/// an empty list is `<undef/>`, not an empty array (measured on aditi,
/// 2026-10-16 — `GetExperiences`, `ExperiencePreferences` and
/// `RegionExperiences` all answer so, while the relationship lists of
/// [`build_experience_ids_response`] send `[]`). Both decode to an empty list.
fn uuid_list_or_undef(ids: &[ExperienceKey]) -> Llsd {
    if ids.is_empty() {
        Llsd::Undef
    } else {
        uuid_array_llsd(ids)
    }
}

/// Builds a `GetExperienceInfo` / `FindExperienceByName` reply
/// (`{ experience_keys, error_ids }`) from a list of records — the inverse of
/// [`parse_experience_infos`](crate::parse_experience_infos). Records flagged [`missing`](ExperienceInfo::missing)
/// are emitted as bare ids in `error_ids` (the grid's "could not resolve" form),
/// the rest as full `experience_keys` maps; `error_ids` is omitted when empty.
/// Built on [`Llsd::to_llsd_xml`], so it round-trips through [`parse_llsd_xml`].
#[must_use]
pub fn build_experience_infos_response(infos: &[ExperienceInfo]) -> String {
    Llsd::Map(experience_infos_map(infos)).to_llsd_xml()
}

/// The `{ experience_keys, error_ids }` body shared by the `GetExperienceInfo`
/// and `FindExperienceByName` replies.
fn experience_infos_map(infos: &[ExperienceInfo]) -> HashMap<String, Llsd> {
    let mut keys = Vec::new();
    let mut errors = Vec::new();
    for info in infos {
        if info.missing {
            // As strings, the way aditi writes them; the id decoder takes both.
            errors.push(Llsd::String(info.public_id.to_string()));
        } else {
            keys.push(info.to_llsd());
        }
    }
    let mut map: HashMap<String, Llsd> = HashMap::new();
    let _previous = map.insert("experience_keys".to_owned(), Llsd::Array(keys));
    if !errors.is_empty() {
        let _previous = map.insert("error_ids".to_owned(), Llsd::Array(errors));
    }
    map
}

/// Builds a `FindExperienceByName` reply: the `{ experience_keys, error_ids }`
/// of [`build_experience_infos_response`], plus a `next_page_url` /
/// `previous_page_url` for each neighbouring page that exists — the inverse of
/// [`parse_experience_search_page`](crate::parse_experience_search_page).
///
/// A neighbour that does not exist is written as **no key at all**, not as an
/// empty string: the reference viewer reads these by presence
/// (`LLPanelExperiencePicker::processResponse` calls `content.has(…)`), so an
/// empty `next_page_url` would offer a Next onto nothing.
///
/// The URL itself is a string (as OpenSim's sibling `AvatarPickerSearch` cap
/// writes its own `next_page_url`), and its *value* is not load-bearing for any
/// viewer we know of — none dereference it; they re-query by page number.
/// Passing the query suffix the client would have to append to the cap keeps it
/// honest anyway.
#[must_use]
pub fn build_experience_search_response(
    infos: &[ExperienceInfo],
    next_page_url: Option<&str>,
    previous_page_url: Option<&str>,
) -> String {
    let mut map = experience_infos_map(infos);
    for (field, url) in [
        ("next_page_url", next_page_url),
        ("previous_page_url", previous_page_url),
    ] {
        if let Some(url) = url {
            let _previous = map.insert(field.to_owned(), Llsd::String(url.to_owned()));
        }
    }
    Llsd::Map(map).to_llsd_xml()
}

/// Builds an `AgentExperiences` / `GetAdminExperiences` / `GetCreatorExperiences`
/// / `GroupExperiences` reply (`{ experience_ids }`) — the inverse of
/// [`parse_experience_ids`](crate::parse_experience_ids).
#[must_use]
pub fn build_experience_ids_response(ids: &[ExperienceKey]) -> String {
    Llsd::Map(HashMap::from([(
        "experience_ids".to_owned(),
        uuid_array_llsd(ids),
    )]))
    .to_llsd_xml()
}

/// Builds a `GetExperiences` / `ExperiencePreferences` reply
/// (`{ experiences, blocked }`) — the inverse of
/// [`parse_experience_permissions`](crate::parse_experience_permissions).
#[must_use]
pub fn build_experience_permissions_response(
    allowed: &[ExperienceKey],
    blocked: &[ExperienceKey],
) -> String {
    Llsd::Map(HashMap::from([
        ("experiences".to_owned(), uuid_list_or_undef(allowed)),
        ("blocked".to_owned(), uuid_list_or_undef(blocked)),
    ]))
    .to_llsd_xml()
}

/// Builds a `RegionExperiences` reply (`{ allowed, blocked, trusted }`, the
/// estate's `default`, and a `disabled` key) — the inverse of
/// [`parse_region_experiences`]. (The reply shares its shape with the POST body
/// that [`build_region_experiences_request`](crate::build_region_experiences_request) writes.)
///
/// Written the way Second Life writes it (aditi, 2026-10-16): `default` is on
/// every reply and holds the **nil** id for an estate with no default — which
/// the reference reads as no default (`mDefaultExperience.notNull()` guards the
/// sticky trusted row) — an empty list is `<undef/>`, and a `disabled` key rides
/// along as `<undef/>`. The reference never reads `disabled`; it is written so
/// the reply has the grid's shape, not because anything here gives it meaning.
#[must_use]
pub fn build_region_experiences_response(lists: &RegionExperienceLists) -> String {
    let default_experience = lists
        .default_experience
        .map_or_else(Uuid::nil, |default_experience| default_experience.uuid());
    Llsd::Map(HashMap::from([
        ("allowed".to_owned(), uuid_list_or_undef(&lists.allowed)),
        ("blocked".to_owned(), uuid_list_or_undef(&lists.blocked)),
        ("trusted".to_owned(), uuid_list_or_undef(&lists.trusted)),
        ("default".to_owned(), Llsd::Uuid(default_experience)),
        ("disabled".to_owned(), Llsd::Undef),
    ]))
    .to_llsd_xml()
}

/// Builds an `ExperienceQuery` reply (`{ experiences: { "<id>": bool, … } }`) —
/// the inverse of [`parse_experience_query_reply`](crate::parse_experience_query_reply).
/// The keys are the ids as strings, which is how the reference reads them back
/// (`LLSD::map_iterator` over `result["experiences"]`, each key parsed as an
/// `LLUUID`).
#[must_use]
pub fn build_experience_query_response(admitted: &[(ExperienceKey, bool)]) -> String {
    Llsd::Map(HashMap::from([(
        "experiences".to_owned(),
        Llsd::Map(
            admitted
                .iter()
                .map(|(id, allowed)| (id.to_string(), Llsd::Boolean(*allowed)))
                .collect(),
        ),
    )]))
    .to_llsd_xml()
}

/// Builds an `IsExperienceAdmin` / `IsExperienceContributor` reply
/// (`{ status }`) — the inverse of [`parse_experience_status`](crate::parse_experience_status).
#[must_use]
pub fn build_experience_status_response(status: bool) -> String {
    Llsd::Map(HashMap::from([(
        "status".to_owned(),
        Llsd::Boolean(status),
    )]))
    .to_llsd_xml()
}
