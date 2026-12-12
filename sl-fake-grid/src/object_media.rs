//! Media on a prim: the web page a face shows, kept by the region and read
//! and written over `ObjectMedia` and `ObjectMediaNavigate`.
//!
//! The media is **the region's**, one record a face, held with the prim
//! ([`PrimMedia`], in the scene store). Neither capability answers a change
//! with the media: what says it changed is the prim sent again in a full
//! `ObjectUpdate` to everybody in the region, with a new **media version** in
//! its `MediaURL` — `x-mv:<ten-digit serial>/<agent>`, the serial up by one
//! for every request taken, naming whoever sent it — and a viewer that sees a
//! version it does not hold asks with a `GET`.
//!
//! A face's media flag in the texture entry is the other half of the state:
//! a `GET` states no media for a face without it, and an `ObjectImage` that
//! clears or sets it changes what a `GET` states without moving the version
//! ([`reflagged`]).
//!
//! Where the two live grids disagree — how a refusal is answered, which flags
//! an `UPDATE` sets, what a stranger's `UPDATE` or a short one does, the
//! whitelist, an address with no scheme — is the grid's
//! ([`MediaPolicy`]). Everything here was measured by the `object-media`
//! conformance case on aditi and the local OpenSim (2026-10-12,
//! `book/src/gridspec/media.md` § Media on a prim). Not measured, and so
//! answered by the nearest measured rule: the group bit of the two
//! permissions, a stranger's first `UPDATE` of a prim with no media (refused,
//! or announced, as any other), and a navigation's `CHANGED_MEDIA` on Second
//! Life (raised, as OpenSim raises it).

use std::collections::HashMap;

use sl_lsl_runtime::vm::prim::Media;
use sl_proto::{
    Object, ObjectMediaAnswer, ObjectMediaCall, ObjectMediaFault, RegionLocalObjectId, TextureEntry,
};
use sl_types::key::{AgentKey, ObjectKey, OwnerKey};
use sl_wire::{
    Llsd, MEDIA_PERM_ANYONE, MEDIA_PERM_OWNER, MediaEntry, ObjectMediaNavigateRequest,
    ObjectMediaRequest, Permissions,
};

use crate::imitates::{
    EmptyNavigation, MediaAnswers, MediaPolicy, SchemelessNavigation, ShortUpdate, StrangerUpdate,
    UnsetVersion, UpdateFlags,
};
use crate::object_edits::GroupRights;
use crate::world::SceneFixtures;

/// The bit of a face's media byte that says it shows media.
const MEDIA_FLAG: u8 = 0x01;

/// The prefix of a media version.
const VERSION_PREFIX: &str = "x-mv:";

/// One face's media, as the region keeps it: the record's settings, and its
/// two addresses as text — both grids keep whatever a navigation hands them,
/// URL or not (`https://not a url` on Second Life, `not a url` on OpenSim).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FaceMedia {
    /// The record's settings. Its two addresses are not read: the ones kept
    /// are [`home_url`](Self::home_url) and
    /// [`current_url`](Self::current_url).
    pub(crate) entry: MediaEntry,
    /// The address the media starts at.
    pub(crate) home_url: String,
    /// The address it shows now.
    pub(crate) current_url: String,
}

impl FaceMedia {
    /// The record `entry` states, its addresses as written.
    pub(crate) fn new(entry: MediaEntry) -> Self {
        Self {
            home_url: sl_wire::optional_url_to_wire(entry.home_url.as_ref()),
            current_url: sl_wire::optional_url_to_wire(entry.current_url.as_ref()),
            entry,
        }
    }

    /// The record as a `GET` states it, its whitelist left out when empty
    /// unless the grid always states it.
    fn to_llsd(&self, policy: &MediaPolicy) -> Llsd {
        let entry = &self.entry;
        let flag = |value: bool| Llsd::Boolean(value);
        let mut map = HashMap::from([
            ("alt_image_enable".to_owned(), flag(entry.alt_image_enable)),
            ("auto_loop".to_owned(), flag(entry.auto_loop)),
            ("auto_play".to_owned(), flag(entry.auto_play)),
            ("auto_scale".to_owned(), flag(entry.auto_scale)),
            ("auto_zoom".to_owned(), flag(entry.auto_zoom)),
            ("controls".to_owned(), Llsd::Integer(entry.controls)),
            (
                "current_url".to_owned(),
                Llsd::String(self.current_url.clone()),
            ),
            (
                "first_click_interact".to_owned(),
                flag(entry.first_click_interact),
            ),
            (
                "height_pixels".to_owned(),
                Llsd::Integer(entry.height_pixels),
            ),
            ("home_url".to_owned(), Llsd::String(self.home_url.clone())),
            (
                "perms_control".to_owned(),
                Llsd::Integer(i32::from(entry.perms_control)),
            ),
            (
                "perms_interact".to_owned(),
                Llsd::Integer(i32::from(entry.perms_interact)),
            ),
            ("whitelist_enable".to_owned(), flag(entry.whitelist_enable)),
            ("width_pixels".to_owned(), Llsd::Integer(entry.width_pixels)),
        ]);
        if policy.whitelist_always_stated || !entry.whitelist.is_empty() {
            let _none = map.insert(
                "whitelist".to_owned(),
                Llsd::Array(entry.whitelist.iter().cloned().map(Llsd::String).collect()),
            );
        }
        Llsd::Map(map)
    }

    /// Whether `who` may navigate the face: its owner by the owner bit (or
    /// always, where the grid does not hold the owner to it), anybody else by
    /// the anybody bit.
    const fn may_interact(&self, owner: bool, policy: &MediaPolicy) -> bool {
        if owner {
            policy.owner_always_interacts || self.entry.perms_interact & MEDIA_PERM_OWNER != 0
        } else {
            self.entry.perms_interact & MEDIA_PERM_ANYONE != 0
        }
    }
}

/// The media of one prim: a record a face, [`None`] for a face with none.
///
/// The list may be shorter or longer than the prim has faces: OpenSim takes
/// the first `UPDATE` of a prim whole, however many records it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PrimMedia {
    /// Each face's record.
    pub(crate) faces: Vec<Option<FaceMedia>>,
}

impl PrimMedia {
    /// The media `entries` state, a record a face.
    pub(crate) fn of(entries: &[Option<MediaEntry>]) -> Self {
        Self {
            faces: entries
                .iter()
                .map(|entry| entry.clone().map(FaceMedia::new))
                .collect(),
        }
    }
}

/// What the region does about one call on media.
#[derive(Debug)]
pub(crate) struct Outcome {
    /// What the capability answers.
    pub(crate) answer: ObjectMediaAnswer,
    /// The prim as everybody in the region is to be sent it in full, where
    /// the call is told.
    pub(crate) told: Option<Object>,
}

impl Outcome {
    /// An answer that changes nothing and tells nobody.
    const fn quiet(answer: ObjectMediaAnswer) -> Self {
        Self { answer, told: None }
    }
}

/// Why a call is refused, before the grid says it in its own words.
#[derive(Debug)]
enum Refusal {
    /// A prim, a face or a record that is not there: Second Life's `404`.
    Missing,
    /// A request understood and not served: Second Life's `error` map.
    Error {
        /// The code.
        code: i32,
        /// The words.
        message: String,
    },
}

/// `refusal` in the grid's words.
fn refused(policy: &MediaPolicy, refusal: Refusal) -> ObjectMediaAnswer {
    match (policy.answers, refusal) {
        (MediaAnswers::BadRequests, _refusal) => ObjectMediaAnswer::Status(400),
        (MediaAnswers::ErrorMaps, Refusal::Missing) => ObjectMediaAnswer::Status(404),
        (MediaAnswers::ErrorMaps, Refusal::Error { code, message }) => {
            ObjectMediaAnswer::Body(Llsd::Map(HashMap::from([(
                "error".to_owned(),
                Llsd::Map(HashMap::from([
                    ("code".to_owned(), Llsd::Integer(code)),
                    ("message".to_owned(), Llsd::String(message)),
                ])),
            )])))
        }
    }
}

/// Answers one call on media from the session whose agent `rights` names,
/// changing the region's media as the grid would.
pub(crate) fn answer(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    call: &ObjectMediaCall,
) -> Outcome {
    let policy = world.media;
    match call {
        ObjectMediaCall::Media(Ok(ObjectMediaRequest::Get { object_id })) => {
            Outcome::quiet(get(world, *object_id))
        }
        ObjectMediaCall::Media(Ok(ObjectMediaRequest::Update { object_id, faces })) => {
            update(world, rights, *object_id, faces)
        }
        ObjectMediaCall::Navigate(Ok(navigate)) => self::navigate(world, rights, navigate),
        ObjectMediaCall::Media(Err(fault)) => Outcome::quiet(match (policy.answers, fault) {
            (MediaAnswers::BadRequests, _fault) => ObjectMediaAnswer::Status(400),
            (MediaAnswers::ErrorMaps, ObjectMediaFault::NotPost) => ObjectMediaAnswer::Status(503),
            (MediaAnswers::ErrorMaps, ObjectMediaFault::Unreadable) => {
                ObjectMediaAnswer::Status(400)
            }
            (MediaAnswers::ErrorMaps, ObjectMediaFault::NoVerb) => refused(
                &policy,
                Refusal::Error {
                    code: 8006,
                    message: "No verb".to_owned(),
                },
            ),
            (MediaAnswers::ErrorMaps, ObjectMediaFault::UnknownVerb) => refused(
                &policy,
                Refusal::Error {
                    code: 8006,
                    message: "Invalid verb".to_owned(),
                },
            ),
            (MediaAnswers::ErrorMaps, ObjectMediaFault::NoObject) => refused(
                &policy,
                Refusal::Error {
                    code: 8005,
                    message: "No object_id".to_owned(),
                },
            ),
        }),
        ObjectMediaCall::Navigate(Err(fault)) => Outcome::quiet(match (policy.answers, fault) {
            (MediaAnswers::ErrorMaps, ObjectMediaFault::NotPost) => ObjectMediaAnswer::Status(405),
            (_answers, _fault) => ObjectMediaAnswer::Status(400),
        }),
    }
}

/// How many faces `object` has: what `llGetNumberOfSides` answers for it,
/// and how many records an `UPDATE` must name.
fn sides_of(object: &Object) -> usize {
    crate::prim_state::sides(object)
}

/// Whether face `face` of `object` carries the media flag.
fn flagged(object: &Object, face: usize) -> bool {
    sl_proto::decode_texture_entry(&object.texture_entry, face.saturating_add(1))
        .faces
        .get(face)
        .is_some_and(|face| face.media_flags & MEDIA_FLAG != 0)
}

/// The version a `GET` of `object` states.
fn stated_version(object: &Object, policy: &MediaPolicy) -> String {
    match (object.media_url.as_ref(), policy.unset_version) {
        (Some(version), _unset) => version.as_str().to_owned(),
        (None, UnsetVersion::Empty) => String::new(),
        (None, UnsetVersion::ZeroSerial) => {
            format!("{VERSION_PREFIX}0000000000/{}", uuid::Uuid::nil())
        }
    }
}

/// The version after `object`'s next request taken, naming `sender`: the
/// serial up by one, from one for a prim with none.
fn next_version(object: &Object, sender: uuid::Uuid) -> Option<url::Url> {
    let serial = object
        .media_url
        .as_ref()
        .and_then(|version| version.as_str().strip_prefix(VERSION_PREFIX))
        .and_then(|rest| rest.get(..10))
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or(0);
    format!("{VERSION_PREFIX}{:010}/{sender}", serial.saturating_add(1))
        .parse()
        .ok()
}

/// Whether the agent of `rights` owns `local_id`'s linkset.
fn owns(world: &SceneFixtures, local_id: RegionLocalObjectId, rights: &GroupRights<'_>) -> bool {
    world
        .properties_of(world.root_of(local_id))
        .is_some_and(|record| record.owner == OwnerKey::Agent(rights.agent))
}

/// Answers a `GET` of `object_id`'s records.
fn get(world: &mut SceneFixtures, object_id: ObjectKey) -> ObjectMediaAnswer {
    let policy = world.media;
    let Some(local_id) = world.local_id_of(object_id) else {
        return refused(&policy, Refusal::Missing);
    };
    let Some(object) = world.object_by_local_id(local_id) else {
        return refused(&policy, Refusal::Missing);
    };
    let sides = sides_of(&object);
    let kept = world.objects.media(local_id).cloned();
    let faces: Vec<Option<FaceMedia>> = if policy.get_forgets_unflagged {
        // OpenSim's `HandleObjectMediaRequest`: the list as kept, each face
        // without the flag stated as none — and a list with no face flagged
        // forgotten.
        match kept {
            None => vec![None; sides],
            Some(kept) => {
                let mut faces = kept.faces;
                let mut any = false;
                for (index, face) in faces.iter_mut().enumerate().take(sides) {
                    if flagged(&object, index) {
                        any = true;
                    } else {
                        *face = None;
                    }
                }
                if !any {
                    world.objects.set_media(local_id, None);
                }
                faces
            }
        }
    } else {
        (0..sides)
            .map(|index| {
                if !flagged(&object, index) {
                    return None;
                }
                let face = kept
                    .as_ref()
                    .and_then(|kept| kept.faces.get(index).cloned().flatten());
                face.or_else(|| {
                    policy
                        .set_flag_lends_record
                        .then(|| FaceMedia::new(MediaEntry::default()))
                })
            })
            .collect()
    };
    ObjectMediaAnswer::Body(Llsd::Map(HashMap::from([
        ("object_id".to_owned(), Llsd::Uuid(object_id.uuid())),
        (
            "object_media_version".to_owned(),
            Llsd::String(stated_version(&object, &policy)),
        ),
        (
            "object_media_data".to_owned(),
            Llsd::Array(
                faces
                    .iter()
                    .map(|face| {
                        face.as_ref()
                            .map_or(Llsd::Undef, |face| face.to_llsd(&policy))
                    })
                    .collect(),
            ),
        ),
    ])))
}

/// Answers an `UPDATE` of `object_id`'s records to `entries`.
fn update(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    object_id: ObjectKey,
    entries: &[Option<MediaEntry>],
) -> Outcome {
    let policy = world.media;
    let Some(local_id) = world.local_id_of(object_id) else {
        return Outcome::quiet(refused(&policy, Refusal::Missing));
    };
    let Some(object) = world.object_by_local_id(local_id) else {
        return Outcome::quiet(refused(&policy, Refusal::Missing));
    };
    let sides = sides_of(&object);
    let taken = match policy.answers {
        MediaAnswers::ErrorMaps => ObjectMediaAnswer::Body(Llsd::Undef),
        MediaAnswers::BadRequests => ObjectMediaAnswer::NoBody,
    };
    if !crate::object_rights::may(world, local_id, rights, Permissions::MODIFY) {
        return match policy.stranger_update {
            StrangerUpdate::Refused => Outcome::quiet(refused(
                &policy,
                Refusal::Error {
                    code: 8002,
                    message: format!(
                        "Agent {} does not have edit permission on object {}",
                        rights.agent.uuid(),
                        object_id.uuid()
                    ),
                },
            )),
            StrangerUpdate::Announced => Outcome {
                answer: taken,
                told: version_moved(world, local_id, rights.agent),
            },
        };
    }
    let incoming = PrimMedia::of(entries);
    let kept = world.objects.media(local_id).cloned();
    match (policy.short_update, kept) {
        (ShortUpdate::Refused, _kept) => {
            if entries.len() != sides {
                return Outcome::quiet(refused(
                    &policy,
                    Refusal::Error {
                        code: 8001,
                        message: "Bad input: incorrect number of texture indices".to_owned(),
                    },
                ));
            }
            world.objects.set_media(local_id, Some(incoming.clone()));
        }
        (ShortUpdate::FirstFaceKept, _kept) if entries.len() > sides => {
            return Outcome::quiet(refused(&policy, Refusal::Missing));
        }
        (ShortUpdate::FirstFaceKept, None) => {
            world.objects.set_media(local_id, Some(incoming.clone()));
        }
        (ShortUpdate::FirstFaceKept, Some(mut kept)) => {
            // Face by face over the list kept, failing on the first face the
            // request has no record for; what was written stays.
            let mut complete = true;
            for (index, face) in kept.faces.iter_mut().enumerate() {
                let Some(record) = incoming.faces.get(index) else {
                    complete = false;
                    break;
                };
                face.clone_from(record);
            }
            world.objects.set_media(local_id, Some(kept));
            if !complete {
                return Outcome::quiet(refused(&policy, Refusal::Missing));
            }
            // The flags stay as they were: OpenSim writes them into a texture
            // entry it then overwrites.
            return Outcome {
                answer: taken,
                told: version_moved(world, local_id, rights.agent),
            };
        }
    }
    // Only a prim with no records reaches here on OpenSim, whose flags are
    // set on the faces given media and cleared on none.
    let clear_others = policy.update_flags == UpdateFlags::FollowRecords;
    set_flags(world, local_id, &incoming, clear_others);
    Outcome {
        answer: taken,
        told: version_moved(world, local_id, rights.agent),
    }
}

/// Sets the media flag of every face of `local_id` that `media` gives a
/// record, and clears it on every other where `clear_others`.
fn set_flags(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    media: &PrimMedia,
    clear_others: bool,
) {
    let Some(mut object) = world.object_mut(local_id) else {
        return;
    };
    let sides = sides_of(&object);
    let mut entry = sl_proto::decode_texture_entry(&object.texture_entry, sides);
    let mut changed = false;
    for (index, face) in entry.faces.iter_mut().enumerate() {
        let has = media.faces.get(index).is_some_and(Option::is_some);
        let before = face.media_flags;
        if has {
            face.media_flags |= MEDIA_FLAG;
        } else if clear_others {
            face.media_flags &= !MEDIA_FLAG;
        }
        changed |= face.media_flags != before;
    }
    if changed {
        object.texture_entry = sl_proto::encode_texture_entry(&entry);
    }
}

/// Moves `local_id`'s version up by one naming `sender`, and returns the prim
/// as everybody is to be sent it.
fn version_moved(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    sender: AgentKey,
) -> Option<Object> {
    let mut object = world.object_mut(local_id)?;
    object.media_url = next_version(&object, sender.uuid());
    Some(object.clone())
}

/// Answers a navigation of one face.
fn navigate(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    navigate: &ObjectMediaNavigateRequest,
) -> Outcome {
    let policy = world.media;
    let missing = || Outcome::quiet(refused(&policy, Refusal::Missing));
    let Some(local_id) = world.local_id_of(navigate.object_id) else {
        return missing();
    };
    let face = usize::from(navigate.face);
    let Some(mut media) = world.objects.media(local_id).cloned() else {
        return missing();
    };
    let Some(Some(record)) = media.faces.get_mut(face) else {
        return missing();
    };
    if !record.may_interact(owns(world, local_id, rights), &policy) {
        return Outcome::quiet(refused(
            &policy,
            Refusal::Error {
                code: 8002,
                message: format!(
                    "agent {}: navigate not allowed on object {}",
                    rights.agent.uuid(),
                    navigate.object_id.uuid()
                ),
            },
        ));
    }
    let address = if navigate.url.is_empty() {
        match policy.empty_navigation {
            EmptyNavigation::Refused => return missing(),
            EmptyNavigation::Kept => String::new(),
        }
    } else if navigate.url.parse::<url::Url>().is_err()
        && !navigate.url.contains("://")
        && policy.schemeless_navigation == SchemelessNavigation::Https
    {
        format!("https://{}", navigate.url)
    } else {
        navigate.url.clone()
    };
    if record.entry.whitelist_enable {
        let passes = if record.entry.whitelist.is_empty() {
            policy.empty_whitelist_passes
        } else {
            address
                .parse::<url::Url>()
                .is_ok_and(|url| MediaEntry::url_passes_whitelist(&url, &record.entry.whitelist))
        };
        if !passes {
            return Outcome::quiet(refused(
                &policy,
                Refusal::Error {
                    code: 8003,
                    message: format!("navigate ({address}) did not match whitelist domains"),
                },
            ));
        }
    }
    record.current_url = address;
    world.objects.set_media(local_id, Some(media));
    Outcome {
        answer: ObjectMediaAnswer::Body(Llsd::Undef),
        told: version_moved(world, local_id, rights.agent),
    }
}

/// What an `ObjectImage` that changed `local_id`'s faces from `before` does
/// to its media: a face whose flag it cleared loses its record where the
/// grid drops it. A face it flagged again is stated with whatever the region
/// still keeps, or lent an empty record ([`get`]).
pub(crate) fn reflagged(world: &mut SceneFixtures, local_id: RegionLocalObjectId, before: &Object) {
    if !world.media.cleared_flag_drops_record {
        return;
    }
    let (Some(after), Some(mut media)) = (
        world.object_by_local_id(local_id),
        world.objects.media(local_id).cloned(),
    ) else {
        return;
    };
    for (index, face) in media.faces.iter_mut().enumerate() {
        if flagged(before, index) && !flagged(&after, index) {
            *face = None;
        }
    }
    world.objects.set_media(local_id, Some(media));
}

/// A face's record as a script reads it (`llGetPrimMediaParams`).
pub(crate) fn to_script(face: &FaceMedia) -> Media {
    let entry = &face.entry;
    Media {
        alt_image_enable: entry.alt_image_enable,
        controls: entry.controls,
        current_url: face.current_url.clone(),
        home_url: face.home_url.clone(),
        auto_loop: entry.auto_loop,
        auto_play: entry.auto_play,
        auto_scale: entry.auto_scale,
        auto_zoom: entry.auto_zoom,
        first_click_interact: entry.first_click_interact,
        width: entry.width_pixels,
        height: entry.height_pixels,
        whitelist_enable: entry.whitelist_enable,
        whitelist: entry.whitelist.join(","),
        perms_interact: i32::from(entry.perms_interact),
        perms_control: i32::from(entry.perms_control),
    }
}

/// A face's record as a script wrote it (`llSetPrimMediaParams`).
fn from_script(media: &Media) -> FaceMedia {
    let perms = |value: i32| u8::try_from(value.clamp(0, 7)).unwrap_or(sl_wire::MEDIA_PERM_ALL);
    FaceMedia {
        entry: MediaEntry {
            alt_image_enable: media.alt_image_enable,
            controls: media.controls,
            current_url: media.current_url.parse().ok(),
            home_url: media.home_url.parse().ok(),
            auto_loop: media.auto_loop,
            auto_play: media.auto_play,
            auto_scale: media.auto_scale,
            auto_zoom: media.auto_zoom,
            first_click_interact: media.first_click_interact,
            width_pixels: media.width,
            height_pixels: media.height,
            whitelist_enable: media.whitelist_enable,
            whitelist: media
                .whitelist
                .split(',')
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned)
                .collect(),
            perms_interact: perms(media.perms_interact),
            perms_control: perms(media.perms_control),
        },
        home_url: media.home_url.clone(),
        current_url: media.current_url.clone(),
    }
}

/// Writes the media a script left on the prim `local_id` into the region,
/// `object` being the record the script's write is making: each face whose
/// record changed is set as OpenSim's `SetMediaEntry` sets it — its media
/// flag following the record, and the version up by one naming nobody — and
/// a clear of a face of a prim with no media list changes nothing.
pub(crate) fn write_scripted(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    object: &mut Object,
    media: &[Option<Media>],
) {
    let sides = sides_of(object);
    let mut list = world.objects.media(local_id).cloned();
    let mut entry = sl_proto::decode_texture_entry(&object.texture_entry, sides);
    let mut moved = false;
    for (index, wanted) in media.iter().enumerate().take(sides) {
        let current = list
            .as_ref()
            .and_then(|list| list.faces.get(index))
            .and_then(Option::as_ref)
            .map(to_script);
        if current == *wanted || (list.is_none() && wanted.is_none()) {
            continue;
        }
        let list = list.get_or_insert_with(|| PrimMedia {
            faces: vec![None; sides],
        });
        if list.faces.len() <= index {
            list.faces.resize(index.saturating_add(1), None);
        }
        if let Some(slot) = list.faces.get_mut(index) {
            *slot = wanted.as_ref().map(from_script);
        }
        if let Some(face) = entry.faces.get_mut(index) {
            if wanted.is_some() {
                face.media_flags |= MEDIA_FLAG;
            } else {
                face.media_flags &= !MEDIA_FLAG;
            }
        }
        object.media_url = next_version(object, uuid::Uuid::nil());
        moved = true;
    }
    if moved {
        object.texture_entry = sl_proto::encode_texture_entry(&entry);
        world.objects.set_media(local_id, list);
    }
}

/// Whether two texture entries state the same faces, `sides` of them.
pub(crate) fn same_faces(before: &[u8], after: &[u8], sides: usize) -> bool {
    let decode = |bytes: &[u8]| -> TextureEntry { sl_proto::decode_texture_entry(bytes, sides) };
    decode(before) == decode(after)
}

/// Seeds the region's media from a fixture: each object's records, the media
/// flag on each face given one (as an `UPDATE` setting them would leave it),
/// and a version for an object whose `MediaURL` states none.
pub(crate) fn seed(world: &mut SceneFixtures, media: &[(ObjectKey, Vec<Option<MediaEntry>>)]) {
    for (object_id, entries) in media {
        let Some(local_id) = world.local_id_of(*object_id) else {
            tracing::warn!("a fixture gave media to {object_id:?}, which the region does not have");
            continue;
        };
        let media = PrimMedia::of(entries);
        set_flags(world, local_id, &media, false);
        world.objects.set_media(local_id, Some(media));
        if let Some(mut object) = world.object_mut(local_id)
            && object.media_url.is_none()
        {
            object.media_url = next_version(&object, uuid::Uuid::nil());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FaceMedia, MEDIA_FLAG, Outcome, answer, flagged, next_version, reflagged, seed,
        stated_version, to_script, write_scripted,
    };
    use crate::imitates::ImitatedGrid;
    use crate::object_edits::GroupRights;
    use crate::world::SceneFixtures;
    use pretty_assertions::assert_eq;
    use sl_proto::{Object, ObjectMediaAnswer, ObjectMediaCall, RegionLocalObjectId};
    use sl_types::key::{AgentKey, ObjectKey};
    use sl_types::lsl::Vector;
    use sl_wire::{Llsd, MediaEntry, ObjectMediaNavigateRequest, ObjectMediaRequest};

    /// A cube nobody gave media.
    fn cube() -> Object {
        let origin = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        crate::world::box_prim(
            RegionLocalObjectId(1),
            ObjectKey::from(uuid::Uuid::from_u128(0x10)),
            AgentKey::from(uuid::Uuid::from_u128(0x1)),
            origin.clone(),
            origin,
        )
    }

    /// The version counts up from one, ten digits, naming the sender, from
    /// whatever serial the prim carries.
    #[test]
    fn the_version_counts_requests_and_names_the_sender() -> Result<(), String> {
        let sender = uuid::Uuid::from_u128(0xA9);
        let mut object = cube();
        let first = next_version(&object, sender).ok_or("no first version")?;
        assert_eq!(first.as_str(), format!("x-mv:0000000001/{sender}"));
        object.media_url = Some(first);
        let second = next_version(&object, uuid::Uuid::nil()).ok_or("no second version")?;
        assert_eq!(
            second.as_str(),
            format!("x-mv:0000000002/{}", uuid::Uuid::nil())
        );
        Ok(())
    }

    /// A prim with no media states an empty version on Second Life and a
    /// zero serial naming nobody on OpenSim.
    #[test]
    fn an_unset_version_is_each_grids() {
        let object = cube();
        assert_eq!(
            stated_version(&object, &ImitatedGrid::SecondLife.media_policy()),
            ""
        );
        assert_eq!(
            stated_version(&object, &ImitatedGrid::OpenSim.media_policy()),
            "x-mv:0000000000/00000000-0000-0000-0000-000000000000"
        );
    }

    /// The cube's owner.
    const OWNER: u128 = 0x1;

    /// An avatar who owns nothing in the region.
    const STRANGER: u128 = 0x2;

    /// The cube's id.
    fn cube_id() -> ObjectKey {
        ObjectKey::from(uuid::Uuid::from_u128(0x10))
    }

    /// A region holding the cube alone, run as `grid` runs media.
    fn world(grid: ImitatedGrid) -> SceneFixtures {
        let mut world = SceneFixtures::new();
        world.media = grid.media_policy();
        world.objects.push(cube());
        world
    }

    /// Answers `call` from the avatar `agent`, a member of no group.
    fn call(world: &mut SceneFixtures, agent: u128, call: &ObjectMediaCall) -> Outcome {
        let groups = crate::groups::AgentGroups::default();
        let policy = ImitatedGrid::SecondLife.groups_policy();
        let rights = GroupRights {
            agent: AgentKey::from(uuid::Uuid::from_u128(agent)),
            groups: &groups,
            policy: &policy,
            estate_manager: false,
            god: false,
        };
        answer(world, &rights, call)
    }

    /// A record at `home`, anybody allowed to navigate it.
    fn record(home: &str) -> Option<MediaEntry> {
        let url = home.parse().ok();
        Some(MediaEntry {
            home_url: url.clone(),
            current_url: url,
            ..MediaEntry::default()
        })
    }

    /// An `UPDATE` of the cube to `faces`.
    fn update(faces: Vec<Option<MediaEntry>>) -> ObjectMediaCall {
        ObjectMediaCall::Media(Ok(ObjectMediaRequest::Update {
            object_id: cube_id(),
            faces,
        }))
    }

    /// A `GET` of the cube.
    fn get() -> ObjectMediaCall {
        ObjectMediaCall::Media(Ok(ObjectMediaRequest::Get {
            object_id: cube_id(),
        }))
    }

    /// A navigation of the cube's face `face` to `url`.
    fn navigate(face: u8, url: &str) -> ObjectMediaCall {
        ObjectMediaCall::Navigate(Ok(ObjectMediaNavigateRequest {
            object_id: cube_id(),
            face,
            url: url.to_owned(),
        }))
    }

    /// The cube's six records, media on face 0 and 2 alone.
    fn two_faces() -> Vec<Option<MediaEntry>> {
        vec![
            record("https://a.test/"),
            None,
            record("https://c.test/"),
            None,
            None,
            None,
        ]
    }

    /// Which of the cube's faces carry the media flag.
    fn flags(world: &SceneFixtures) -> Vec<bool> {
        world
            .object_by_local_id(RegionLocalObjectId(1))
            .map(|object| (0..6).map(|face| flagged(&object, face)).collect())
            .unwrap_or_default()
    }

    /// The cube's version.
    fn version(world: &SceneFixtures) -> Option<String> {
        world
            .object_by_local_id(RegionLocalObjectId(1))
            .and_then(|object| object.media_url.map(|url| url.as_str().to_owned()))
    }

    /// The faces a `GET` of the cube states, each as its current address or
    /// none.
    fn stated(world: &mut SceneFixtures) -> Vec<Option<String>> {
        let outcome = call(world, OWNER, &get());
        let ObjectMediaAnswer::Body(body) = outcome.answer else {
            return Vec::new();
        };
        body.get("object_media_data")
            .and_then(Llsd::as_array)
            .map(|faces| {
                faces
                    .iter()
                    .map(|face| {
                        face.get("current_url")
                            .and_then(Llsd::as_str)
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The code of a Second Life error map.
    fn code(answer: &ObjectMediaAnswer) -> Option<i64> {
        let ObjectMediaAnswer::Body(body) = answer else {
            return None;
        };
        body.get("error")
            .and_then(|error| error.get("code"))
            .and_then(Llsd::as_i32)
            .map(i64::from)
    }

    /// The owner's `UPDATE` on Second Life is taken: the records kept, the
    /// flags following them, the version one up naming the owner, and the
    /// prim sent to everybody.
    #[test]
    fn an_update_on_second_life_sets_records_flags_and_version() {
        let mut world = world(ImitatedGrid::SecondLife);
        let outcome = call(&mut world, OWNER, &update(two_faces()));
        assert!(matches!(
            outcome.answer,
            ObjectMediaAnswer::Body(Llsd::Undef)
        ));
        assert!(outcome.told.is_some());
        assert_eq!(flags(&world), vec![true, false, true, false, false, false]);
        assert_eq!(
            version(&world),
            Some(format!("x-mv:0000000001/{}", uuid::Uuid::from_u128(OWNER)))
        );
        assert_eq!(
            stated(&mut world),
            vec![
                Some("https://a.test/".to_owned()),
                None,
                Some("https://c.test/".to_owned()),
                None,
                None,
                None,
            ]
        );
        // A second `UPDATE` clearing face 2 clears its flag too.
        let mut fewer = two_faces();
        if let Some(face) = fewer.get_mut(2) {
            *face = None;
        }
        let _outcome = call(&mut world, OWNER, &update(fewer));
        assert_eq!(flags(&world), vec![true, false, false, false, false, false]);
    }

    /// An `UPDATE` naming fewer records than faces is refused whole on Second
    /// Life; on OpenSim, against a prim with media, it writes the faces it
    /// reaches and answers `400`, moving no version and telling nobody.
    #[test]
    fn a_short_update_is_each_grids() {
        let mut second_life = world(ImitatedGrid::SecondLife);
        let outcome = call(
            &mut second_life,
            OWNER,
            &update(vec![record("https://a.test/")]),
        );
        assert_eq!(code(&outcome.answer), Some(8001));
        assert!(outcome.told.is_none());
        assert_eq!(version(&second_life), None);

        let mut opensim = world(ImitatedGrid::OpenSim);
        let _outcome = call(&mut opensim, OWNER, &update(two_faces()));
        let before = version(&opensim);
        let outcome = call(
            &mut opensim,
            OWNER,
            &update(vec![record("https://z.test/")]),
        );
        assert!(matches!(outcome.answer, ObjectMediaAnswer::Status(400)));
        assert!(outcome.told.is_none());
        assert_eq!(version(&opensim), before);
        assert_eq!(
            stated(&mut opensim).first().cloned().flatten(),
            Some("https://z.test/".to_owned())
        );
    }

    /// A stranger's `UPDATE` is refused on Second Life; on OpenSim it writes
    /// nothing but moves the version naming the stranger and tells everybody.
    #[test]
    fn a_strangers_update_is_each_grids() {
        let mut second_life = world(ImitatedGrid::SecondLife);
        let outcome = call(&mut second_life, STRANGER, &update(two_faces()));
        assert_eq!(code(&outcome.answer), Some(8002));
        assert!(outcome.told.is_none());

        let mut opensim = world(ImitatedGrid::OpenSim);
        let _outcome = call(&mut opensim, OWNER, &update(two_faces()));
        let outcome = call(&mut opensim, STRANGER, &update(vec![None; 6]));
        assert!(matches!(outcome.answer, ObjectMediaAnswer::NoBody));
        assert!(outcome.told.is_some());
        assert_eq!(
            version(&opensim),
            Some(format!(
                "x-mv:0000000002/{}",
                uuid::Uuid::from_u128(STRANGER)
            ))
        );
        assert_eq!(
            stated(&mut opensim).first().cloned().flatten(),
            Some("https://a.test/".to_owned())
        );
    }

    /// A navigation moves the face's address and the version: an address with
    /// no scheme gains `https://` on Second Life alone, an empty one is a
    /// `404` there and kept on OpenSim, and a whitelist miss is refused.
    #[test]
    fn a_navigation_is_each_grids() {
        let mut second_life = world(ImitatedGrid::SecondLife);
        let _outcome = call(&mut second_life, OWNER, &update(two_faces()));
        let outcome = call(&mut second_life, STRANGER, &navigate(0, "b.test/page"));
        assert!(matches!(
            outcome.answer,
            ObjectMediaAnswer::Body(Llsd::Undef)
        ));
        assert!(outcome.told.is_some());
        assert_eq!(
            stated(&mut second_life).first().cloned().flatten(),
            Some("https://b.test/page".to_owned())
        );
        assert_eq!(
            version(&second_life),
            Some(format!(
                "x-mv:0000000002/{}",
                uuid::Uuid::from_u128(STRANGER)
            ))
        );
        let empty = call(&mut second_life, OWNER, &navigate(0, ""));
        assert!(matches!(empty.answer, ObjectMediaAnswer::Status(404)));
        let missing = call(&mut second_life, OWNER, &navigate(1, "https://b.test/"));
        assert!(matches!(missing.answer, ObjectMediaAnswer::Status(404)));

        let mut opensim = world(ImitatedGrid::OpenSim);
        let _outcome = call(&mut opensim, OWNER, &update(two_faces()));
        let _outcome = call(&mut opensim, OWNER, &navigate(0, "b.test/page"));
        let _outcome = call(&mut opensim, OWNER, &navigate(2, ""));
        let faces = stated(&mut opensim);
        assert_eq!(
            faces.first().cloned().flatten(),
            Some("b.test/page".to_owned())
        );
        assert_eq!(faces.get(2).cloned().flatten(), Some(String::new()));

        let mut listed = world(ImitatedGrid::SecondLife);
        let mut faces = two_faces();
        if let Some(Some(face)) = faces.first_mut() {
            face.whitelist_enable = true;
            face.whitelist = vec!["a.test".to_owned()];
        }
        let _outcome = call(&mut listed, OWNER, &update(faces));
        let miss = call(&mut listed, OWNER, &navigate(0, "https://b.test/"));
        assert_eq!(code(&miss.answer), Some(8003));
        let hit = call(&mut listed, OWNER, &navigate(0, "https://a.test/other"));
        assert!(matches!(hit.answer, ObjectMediaAnswer::Body(Llsd::Undef)));
    }

    /// On OpenSim a `GET` forgets a list none of whose faces is flagged; on
    /// Second Life a cleared flag drops that face's record, and a face
    /// flagged again is lent an empty one.
    #[test]
    fn a_cleared_flag_is_each_grids() {
        let clear_all = |world: &mut SceneFixtures| {
            let before = world.object_by_local_id(RegionLocalObjectId(1));
            if let Some(mut object) = world.object_mut(RegionLocalObjectId(1)) {
                let mut entry = sl_proto::decode_texture_entry(&object.texture_entry, 6);
                for face in &mut entry.faces {
                    face.media_flags &= !MEDIA_FLAG;
                }
                object.texture_entry = sl_proto::encode_texture_entry(&entry);
            }
            before
        };
        let mut opensim = world(ImitatedGrid::OpenSim);
        let _outcome = call(&mut opensim, OWNER, &update(two_faces()));
        let _before = clear_all(&mut opensim);
        assert_eq!(stated(&mut opensim), vec![None; 6]);
        assert!(opensim.objects.media(RegionLocalObjectId(1)).is_none());

        let mut second_life = world(ImitatedGrid::SecondLife);
        let _outcome = call(&mut second_life, OWNER, &update(two_faces()));
        if let Some(before) = clear_all(&mut second_life) {
            reflagged(&mut second_life, RegionLocalObjectId(1), &before);
        }
        let kept = second_life
            .objects
            .media(RegionLocalObjectId(1))
            .map(|media| media.faces.iter().filter(|face| face.is_some()).count());
        assert_eq!(kept, Some(0));
        if let Some(mut object) = second_life.object_mut(RegionLocalObjectId(1)) {
            let mut entry = sl_proto::decode_texture_entry(&object.texture_entry, 6);
            if let Some(face) = entry.faces.first_mut() {
                face.media_flags |= MEDIA_FLAG;
            }
            object.texture_entry = sl_proto::encode_texture_entry(&entry);
        }
        assert_eq!(
            stated(&mut second_life).first().cloned().flatten(),
            Some(String::new())
        );
    }

    /// A fixture's media is seeded with the faces' flags and a version, and
    /// outlives the copy a region is started from.
    #[test]
    fn seeded_media_outlives_the_regions_copy() {
        let mut fixture = world(ImitatedGrid::SecondLife);
        seed(&mut fixture, &[(cube_id(), two_faces())]);
        let mut region = fixture.clone();
        assert_eq!(flags(&region), vec![true, false, true, false, false, false]);
        assert_eq!(
            version(&region),
            Some(format!("x-mv:0000000001/{}", uuid::Uuid::nil()))
        );
        assert_eq!(
            stated(&mut region).first().cloned().flatten(),
            Some("https://a.test/".to_owned())
        );
    }

    /// A script's write of a face's media sets the record and the flag and
    /// moves the version naming nobody; a clear of a face of a prim with no
    /// media changes nothing.
    #[test]
    fn a_script_write_moves_the_version_naming_nobody() {
        let mut world = world(ImitatedGrid::SecondLife);
        let mut object = cube();
        write_scripted(
            &mut world,
            RegionLocalObjectId(1),
            &mut object,
            &vec![None; 6],
        );
        assert_eq!(object.media_url, None);
        assert!(world.objects.media(RegionLocalObjectId(1)).is_none());

        let face = FaceMedia::new(record("https://s.test/").unwrap_or_default());
        let mut media = vec![None; 6];
        if let Some(slot) = media.get_mut(1) {
            *slot = Some(to_script(&face));
        }
        write_scripted(&mut world, RegionLocalObjectId(1), &mut object, &media);
        assert_eq!(
            object.media_url.as_ref().map(url::Url::as_str),
            Some(format!("x-mv:0000000001/{}", uuid::Uuid::nil()).as_str())
        );
        assert!(flagged(&object, 1));
        assert!(!flagged(&object, 0));
        assert_eq!(
            world
                .objects
                .media(RegionLocalObjectId(1))
                .and_then(|media| media.faces.get(1).cloned().flatten()),
            Some(face)
        );
    }
}
