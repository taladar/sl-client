//! In-world spatial sounds (`viewer-in-world-sounds`): the `llTriggerSound`
//! one-shots, looped / attached object sounds, and the sound-gain and preload
//! side-signals the simulator already sends but the viewer never consumed.
//!
//! The receive protocol (`protocol-22`) is done and rides in on
//! [`SlEvent`]:
//!
//! - [`SlSessionEvent::SoundTrigger`] — a fire-and-forget spatial one-shot at a
//!   given region position and gain.
//! - [`SlSessionEvent::AttachedSound`] — a sound bound to an object, carrying
//!   [`SoundFlags`](sl_client_bevy::SoundFlags) (`LOOP` / `STOP` / the sync +
//!   queue bits); it follows the object as it moves and stops when the object is
//!   removed.
//! - [`SlSessionEvent::AttachedSoundGainChange`] — a live gain change for an
//!   object's attached sound, applied without restarting the loop.
//! - [`SlSessionEvent::PreloadSound`] — a hint to fetch a clip before it is
//!   triggered, so the trigger is not late.
//!
//! There is a **fifth** source, and it is the one that matters most: the
//! `sound` / `gain` / `sound_flags` / `sound_radius` fields of an
//! [`SlSessionEvent::ObjectAdded`] / [`SlSessionEvent::ObjectUpdated`]. A
//! *looping* sound is not announced by a message at all — `llLoopSound` writes
//! it onto the prim and the region sends a full object update, so an avatar
//! arriving after the loop started hears it too (OpenSim's
//! `SoundModule::LoopSound` says why in a comment; stopping one is the same
//! update with a nil sound and the `STOP` flag). Both sources funnel into one
//! `apply_attached_sound`, as the reference viewer funnels both into
//! `LLViewerObject::setAttachedSound`.
//!
//! Everything plays through the one shared [`Mixer`] on its [`Bus::Sfx`], decoded
//! once by the [`SoundCache`] and spatialised
//! against the listener the camera drives. The mixer's own source cap and
//! priority eviction (`sl_audio`'s [`VoicePool`](sl_audio::VoicePool)) handle the
//! "SL asks for more sounds than any device wants" problem, so this module never
//! has to cap voices itself.
//!
//! Muting is honoured up front: a sound whose owner **or** object is on the mute
//! list ([`MuteModel`]) is never started. Every sound path — trigger and
//! attached — goes through the one `muted` predicate, so the
//! per-entry **object-sounds exception** (the reference's
//! `LLMute::flagObjectSounds`: a mute whose "Block Object Sounds" toggle is off
//! still lets that source be heard) applies uniformly.
//!
//! **Parcel-local sound** (`SOUND_LOCAL`) is honoured through
//! `ParcelAudibility`, the reference viewer's `LLViewerParcelMgr::canHearSound`
//! reduced to the data we decode: a one-shot the agent cannot hear is dropped,
//! and an inaudible attached sound is driven to silence (kept time-coherent, it
//! returns when the agent re-enters the parcel).
//!
//! **Collision sounds** are the grid's: a simulator triggers one as an
//! ordinary [`SoundTrigger`](SlSessionEvent::SoundTrigger) naming one of the
//! material-pair sounds ([`COLLISION_SOUNDS`]) when physical objects meet, at
//! a gain it scales by the impact, and the viewer only drops those while
//! [`SETTING_COLLISION_SOUNDS`] is off, as the reference's
//! `process_sound_trigger` does. The viewer makes none of its own: it used to
//! play a material sound wherever it found two physical prims touching among
//! the positions it was sent, which on top of the grid's own was a second
//! sound for one impact and a sound at each bounce
//! (`test-e2e-live-collision-sounds`).
//!
//! **Gesture sounds** are triggers too: a gesture's sound step sends a
//! `SoundTrigger` the grid echoes to everyone near, the agent included, with
//! the avatar as its object. The agent's own gesture is heard from that echo;
//! another resident's is dropped while [`SETTING_GESTURE_SOUNDS`] is off, as
//! in the reference.
//!
//! Not yet done here, tracked on the roadmap task: sample-accurate **sync master
//! / slave** and **queue** semantics (looped attached sounds play, but not
//! phase-locked across objects), and the phase-2 **occlusion / HRTF** pass. A
//! one-shot / attached sound plays pan + distance + rolloff today, which is the
//! reference's floor.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_audio::{AudioMixer as _, Bus, Importance, Mixer, SpatialParams, VoiceId};
use sl_client_bevy::{
    AssetKey, MuteFlags, ObjectKey, ParcelFlags, RegionHandle, SlAgentParcel, SlEvent, SlIdentity,
    SlParcelOverlay, SlSessionEvent, Uuid,
};

use crate::coords::{bevy_to_sl_vec, region_offset_bevy, sl_to_bevy_vec};
use crate::settings::ViewerSettings;
use crate::social::MuteModel;
use crate::sound_cache::SoundCache;
use crate::world_api::DerenderKind;
use crate::world_api::ObjectState;

/// The persisted-settings section [`SETTING_COLLISION_SOUNDS`] lives under.
const AUDIO_SECTION: &[&str] = &["audio"];

/// The reference `EnableCollisionSounds` setting name: whether the grid's
/// material collision sounds play. On by default, like the reference.
/// Scripted `llCollisionSound`s arrive as ordinary `SoundTrigger`s and are
/// not gated by this, as they are not in the reference.
pub const SETTING_COLLISION_SOUNDS: &str = "EnableCollisionSounds";

/// The reference `EnableGestureSounds` setting name: whether the sounds other
/// residents' gestures trigger play. A gesture's sound is a `SoundTrigger`
/// whose object is the avatar that played it; the reference's
/// `process_sound_trigger` drops one from anyone else while this is off, and
/// always plays the agent's own. On by default, like the reference.
pub const SETTING_GESTURE_SOUNDS: &str = "EnableGestureSounds";

/// The material collision sounds a simulator triggers when physical objects
/// meet: Second Life's (Firestorm's `sound_ids.cpp`, `SND_<A>_<B>`) and
/// OpenSim's (`OPENSIM_SND_<A>_<B>`, OpenSim's `CollisionSounds`). A
/// `SoundTrigger` naming one of these is a collision sound, and the
/// reference's `process_sound_trigger` drops it when `EnableCollisionSounds`
/// is off (`LLMaterialTable::isCollisionSound`). The reference recognises the
/// table of the grid it is on; recognising both is the same on either grid,
/// since neither sends the other's.
///
/// Neither table holds OpenSim's one prim-on-terrain sound
/// (`be7295c0-a158-11e1-b3dd-0807200c9a66`), so, as in the reference, that
/// one plays whatever the setting says.
pub const COLLISION_SOUNDS: [Uuid; 56] = [
    // Second Life: stone, metal, glass, wood, flesh, rubber, plastic.
    uuid::uuid!("9538f37c-456e-4047-81be-6435045608d4"),
    uuid::uuid!("aca261d8-e145-4610-9e20-9eff990f2c12"),
    uuid::uuid!("24babf58-7156-4841-9a3f-761bdbb8e237"),
    uuid::uuid!("8c0f84c3-9afd-4396-b5f5-9bca2c911c20"),
    uuid::uuid!("55c3e0ce-275a-46fa-82ff-e0465f5e8703"),
    uuid::uuid!("0642fba6-5dcf-4d62-8e7b-94dbb529d117"),
    uuid::uuid!("25a863e8-dc42-4e8a-a357-e76422ace9b5"),
    uuid::uuid!("9e5c1297-6eed-40c0-825a-d9bcd86e3193"),
    uuid::uuid!("bc4a4348-cfcc-4e5e-908e-8a52a8915fe6"),
    uuid::uuid!("874a26fd-142f-4173-8c5b-890cd846c74d"),
    uuid::uuid!("14209133-4961-4acc-9649-53fc38ee1667"),
    uuid::uuid!("e534761c-1894-4b61-b20c-658a6fb68157"),
    uuid::uuid!("8761f73f-6cf9-4186-8aaa-0948ed002db1"),
    uuid::uuid!("6a45ba0b-5775-4ea8-8513-26008a17f873"),
    uuid::uuid!("6e3fb0f7-6d9c-42ca-b86b-1122ff562d7d"),
    uuid::uuid!("75872e8c-bc39-451b-9b0b-042d7ba36cba"),
    uuid::uuid!("992a6d1b-8c77-40e0-9495-4098ce539694"),
    uuid::uuid!("2de4da5a-faf8-46be-bac6-c4d74f1e5767"),
    uuid::uuid!("063c97d3-033a-4e9b-98d8-05c8074922cb"),
    uuid::uuid!("be582e5d-b123-41a2-a150-454c39e961c8"),
    uuid::uuid!("c70141d4-ba06-41ea-bcbc-35ea81cb8335"),
    uuid::uuid!("7d1826f4-24c4-4aac-8c2e-eff45df37783"),
    uuid::uuid!("dce5fdd4-afe4-4ea1-822f-dd52cac46b08"),
    uuid::uuid!("51011582-fbca-4580-ae9e-1a5593f094ec"),
    uuid::uuid!("68d62208-e257-4d0c-bbe2-20c9ea9760bb"),
    uuid::uuid!("153c8bf7-fb89-4d89-b263-47e58b1b4774"),
    uuid::uuid!("75cf3ade-9a5b-4c4d-bb35-f9799bda7fb2"),
    uuid::uuid!("0e24a717-b97e-4b77-9c94-b59a5a88b2da"),
    // OpenSim: `08<a>20<b>c9a66` for materials a <= b, in the order stone 0,
    // metal 1, glass 2, wood 3, flesh 4, plastic 5, rubber 6.
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800200c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800201c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800202c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800203c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800204c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0800206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801201c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801202c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801203c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801204c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0801206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0802202c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0802203c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0802204c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0802205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0802206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0803203c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0803204c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0803205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0803206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0804204c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0804205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0804206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0805205c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0805206c9a66"),
    uuid::uuid!("be7295c0-a158-11e1-b3dd-0806206c9a66"),
];

/// Whether `sound` is one of the grids' material collision sounds
/// ([`COLLISION_SOUNDS`]).
#[must_use]
pub fn is_collision_sound(sound: Uuid) -> bool {
    COLLISION_SOUNDS.contains(&sound)
}

/// A collision sound was queued to play: written once for each, so that a
/// test can count what the viewer plays against what the grid triggered.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollisionSoundQueued;

/// The parcel-local (`SOUND_LOCAL`) audibility check, grouped so the sound
/// systems take one param rather than three. Mirrors the reference viewer's
/// `LLViewerParcelMgr::canHearSound`.
#[derive(SystemParam)]
pub(crate) struct ParcelAudibility<'w> {
    /// The decoded parcel-overlay grids (per region) carrying the per-square
    /// `sound_local` bit.
    overlay: Res<'w, SlParcelOverlay>,
    /// The agent's current parcel (its membership bitmap and flags).
    agent_parcel: Res<'w, SlAgentParcel>,
    /// The agent's identity, read for its current region handle, so a sound in a
    /// different region is known not to be in the agent's parcel.
    identity: Res<'w, SlIdentity>,
}

/// What starting a world sound goes through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the clock a start time is
/// stamped from, the clip cache a decode is requested in, the sound state the
/// intent is recorded on, the object mirror a position is looked up in, and the
/// two gates every sound passes (the mute list and parcel audibility).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SoundStage<'w> {
    /// The clock a sound's start time is stamped from.
    time: Res<'w, Time>,
    /// The clip cache, which a not-yet-decoded asset is requested in.
    cache: ResMut<'w, SoundCache>,
    /// Where the intent to play is recorded, for `drive_world_sounds` to turn
    /// into a voice.
    sounds: ResMut<'w, WorldSounds>,
    /// The object mirror a sound's world position is read from.
    state: Res<'w, ObjectState>,
    /// The mute list, the first gate a sound passes.
    mutes: Res<'w, MuteModel>,
    /// Parcel audibility, the last one.
    parcel: ParcelAudibility<'w>,
}

impl ParcelAudibility<'_> {
    /// The agent's current region handle, if known.
    fn agent_region(&self) -> Option<RegionHandle> {
        self.identity.region_handle
    }

    /// Whether a sound at region-local (`x`, `y`) in `sound_region` is audible to
    /// the agent under parcel-local (`SOUND_LOCAL`) clamping.
    fn audible(&self, sound_region: RegionHandle, x: f32, y: f32) -> bool {
        let agent_parcel = self.agent_parcel.current.as_ref();
        let in_agent_parcel = self.agent_region() == Some(sound_region)
            && agent_parcel.is_some_and(|parcel| parcel.contains_point(x, y));
        let agent_parcel_sound_local =
            agent_parcel.is_some_and(|parcel| parcel.flags().contains(ParcelFlags::SOUND_LOCAL));
        let source_sound_local = self
            .overlay
            .grid_of(sound_region)
            .and_then(|grid| grid.cell_at_region_local(x, y))
            .is_some_and(|cell| cell.sound_local);
        audible_from_flags(
            in_agent_parcel,
            agent_parcel_sound_local,
            source_sound_local,
        )
    }
}

/// The reference viewer's `canHearSound` decision reduced to its three booleans:
/// a sound in the agent's own parcel is always heard; otherwise a sound-local
/// agent parcel hears nothing outside it, and a sound-local *source* parcel is
/// not heard from outside; anything else is audible.
const fn audible_from_flags(
    in_agent_parcel: bool,
    agent_parcel_sound_local: bool,
    source_sound_local: bool,
) -> bool {
    if in_agent_parcel {
        return true;
    }
    if agent_parcel_sound_local {
        return false;
    }
    !source_sound_local
}

/// How long a queued one-shot waits for its clip to decode before it is dropped
/// as too late to be worth playing (seconds). A trigger whose asset has not
/// arrived within this window is stale — the moment it marked has passed.
const ONESHOT_MAX_WAIT_SECONDS: f32 = 4.0;

/// A `SoundTrigger` one-shot whose clip is still being fetched / decoded, held
/// until the clip is ready (then played) or it goes stale ([`ONESHOT_MAX_WAIT_SECONDS`]).
struct PendingOneShot {
    /// The sound asset to play.
    sound: AssetKey,
    /// The world (scene-space) position to play it at.
    position: Vec3,
    /// The linear gain in `[0.0, 1.0]`.
    gain: f32,
    /// The wall-clock time ([`Time::elapsed_secs`]) the trigger arrived, for the
    /// staleness cutoff.
    enqueued: f32,
}

/// How long an attached sound waits for the object it is bound to before it is
/// given up on (seconds).
///
/// The wait exists because the two halves arrive out of order: a looping sound
/// rides in on the object's *own* update, and the entity that update spawns is
/// not in [`ObjectState`] until its deferred build lands — so "no entity yet"
/// is the normal state for the first frames of every attached sound, not a
/// reason to forget it. An object that never turns up at all (a `KillObject`
/// raced the sound, a neighbour region dropped it) frees its entry here.
const ATTACHED_ORPHAN_SECONDS: f32 = 10.0;

/// A sound attached to an object: it follows the object's world position and
/// keeps playing (looped) until the object stops it or is removed.
struct AttachedSoundVoice {
    /// The sound asset bound to the object.
    sound: AssetKey,
    /// The current linear gain in `[0.0, 1.0]` (an `AttachedSoundGainChange`
    /// updates this live).
    gain: f32,
    /// Whether the sound loops (the `LOOP` flag); a non-looping attached sound is
    /// removed once it finishes.
    looped: bool,
    /// The distance beyond which the sound is inaudible, in metres — the
    /// object update's `Radius` (the reference's `mSoundCutOffRadius`). `None`
    /// for a sound the simulator announced with an `AttachedSound` message,
    /// which carries no radius, and for the `0.0` a prim whose script never set
    /// one sends; both mean "no cutoff of its own".
    cutoff_radius: Option<f32>,
    /// The playing voice in the mixer, or `None` while the clip is still being
    /// fetched / decoded.
    voice: Option<VoiceId>,
    /// The wall-clock time ([`Time::elapsed_secs`]) the object this is bound to
    /// was last seen in [`ObjectState`], or when the sound was announced if it
    /// has not been seen yet — the start of the [`ATTACHED_ORPHAN_SECONDS`]
    /// wait.
    seen: f32,
}

/// The in-world sound state: one-shots waiting on their clip, the attached-sound
/// voices by object, and voices to stop next frame.
#[derive(Resource, Default)]
pub(crate) struct WorldSounds {
    /// `SoundTrigger` one-shots whose clip has not decoded yet.
    pending_oneshots: Vec<PendingOneShot>,
    /// Attached sounds by object id.
    attached: HashMap<ObjectKey, AttachedSoundVoice>,
    /// Voices to stop on the next drive pass (an object's sound was replaced or
    /// explicitly stopped); the mixer is not available in the event-ingest
    /// system, so the stop is deferred to [`drive_world_sounds`].
    stopping: Vec<VoiceId>,
}

/// Ingest the four sound events into `WorldSounds` and prefetch their clips.
///
/// This has no access to the [`Mixer`] (an ingest system, not the audio pump);
/// it only records intent and requests decodes. [`drive_world_sounds`] turns that
/// into actual voices once the clips are ready and the mixer is in hand.
pub(crate) fn ingest_world_sound_events(
    mut events: MessageReader<SlEvent>,
    stage: SoundStage,
    derender: Res<crate::world_api::DerenderList>,
    settings: Option<Res<ViewerSettings>>,
    identity: Option<Res<SlIdentity>>,
    mut collisions: MessageWriter<CollisionSoundQueued>,
) {
    let agent = identity
        .as_ref()
        .and_then(|identity| identity.agent_id)
        .map(|agent| agent.uuid());
    let SoundStage {
        time,
        mut cache,
        mut sounds,
        state,
        mutes,
        parcel,
    } = stage;
    let now = time.elapsed_secs();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::SoundTrigger {
                sound_id,
                owner_id,
                object_id,
                position,
                region_handle,
                gain,
                ..
            } => {
                // A trigger that names no sound: both live grids pass one on
                // as a viewer sent it (`book/src/gridspec/avatars.md`
                // § Effects and sounds), and there is nothing to fetch.
                if sound_id.is_nil() {
                    continue;
                }
                if muted(&mutes, *owner_id, object_id.uuid()) {
                    continue;
                }
                // A blacklisted sound asset is never played, whoever triggers it
                // (`viewer-derender-blacklist`, the reference's
                // `isBlacklisted(sound_id, AT_SOUND)` in `process_sound_trigger`).
                if derender.blacklists(*sound_id, DerenderKind::Sound) {
                    continue;
                }
                // A material collision sound the grid triggered is heard only
                // while collision sounds are on, as the reference's
                // `process_sound_trigger` has it.
                let collision = is_collision_sound(*sound_id);
                if collision && !collision_sounds_enabled(settings.as_deref()) {
                    continue;
                }
                // Another resident's gesture sound (its object is the avatar
                // that played it) is heard only while gesture sounds are on;
                // the agent's own always is, as in the reference.
                if is_others_gesture_sound(object_id.uuid(), *owner_id, agent)
                    && !gesture_sounds_enabled(settings.as_deref())
                {
                    continue;
                }
                // Parcel-local (`SOUND_LOCAL`) clamp: a one-shot the agent cannot
                // hear from where they stand is dropped outright (it is
                // instantaneous, so re-evaluation never matters).
                if !parcel.audible(*region_handle, position.x, position.y) {
                    continue;
                }
                let sound = AssetKey::from(*sound_id);
                cache.request(sound);
                // Region-local position into absolute scene space, component-wise
                // (a whole-`Vec3` `+` trips `arithmetic_side_effects`).
                let local = sl_to_bevy_vec(position);
                let offset = region_offset_bevy(*region_handle, state.origin());
                let scene = Vec3::new(local.x + offset.x, local.y + offset.y, local.z + offset.z);
                sounds.pending_oneshots.push(PendingOneShot {
                    sound,
                    position: scene,
                    gain: *gain,
                    enqueued: now,
                });
                if collision {
                    collisions.write(CollisionSoundQueued);
                }
            }
            SlSessionEvent::AttachedSound {
                sound_id,
                object_id,
                owner_id,
                gain,
                flags,
            } => {
                if let Some(sound) = apply_attached_sound(
                    &mut sounds,
                    &mutes,
                    &derender,
                    AttachedSoundUpdate {
                        object_id: *object_id,
                        sound_id: *sound_id,
                        owner_id: *owner_id,
                        gain: *gain,
                        flags: *flags,
                        // The message carries no radius; whatever the object
                        // update last said about the cutoff still holds.
                        cutoff_radius: None,
                        now,
                    },
                ) {
                    cache.request(sound);
                }
            }
            // A looping sound is a **field of the object**, not a message: a
            // simulator writes `Sound` / `Gain` / `Flags` / `Radius` onto the
            // prim and sends a full object update, so an avatar arriving after
            // the loop started hears it too (OpenSim's `SoundModule::LoopSound`
            // says so in a comment; the reference viewer reads the same fields
            // in `LLViewerObject::processUpdateMessage`, full and compressed
            // alike). Stopping one comes the same way — `Sound` nil with the
            // `STOP` flag. Without this arm every looped in-world sound is
            // silent for everyone who was not already standing there when it
            // started, which is nearly everyone.
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) => {
                if let Some(sound) = apply_attached_sound(
                    &mut sounds,
                    &mutes,
                    &derender,
                    AttachedSoundUpdate {
                        object_id: object.full_id,
                        sound_id: object.sound,
                        owner_id: object.owner_id,
                        gain: object.gain,
                        flags: sl_client_bevy::SoundFlags(object.sound_flags),
                        // A prim whose script never set a radius sends zero,
                        // which is "no cutoff", not "inaudible everywhere".
                        cutoff_radius: (object.sound_radius > 0.0).then_some(object.sound_radius),
                        now,
                    },
                ) {
                    cache.request(sound);
                }
            }
            SlSessionEvent::AttachedSoundGainChange { object_id, gain } => {
                if let Some(existing) = sounds.attached.get_mut(object_id) {
                    existing.gain = *gain;
                }
            }
            SlSessionEvent::PreloadSound { sounds: preloads } => {
                for preload in preloads {
                    // No point warming a clip that will never be played.
                    if derender.blacklists(preload.sound_id, DerenderKind::Sound) {
                        continue;
                    }
                    cache.request(AssetKey::from(preload.sound_id));
                }
            }
            _other => {}
        }
    }
}

/// One "this object's attached sound is now …" instruction, from either of the
/// two places a simulator states it: an `AttachedSound` message, or the sound
/// fields of an object update.
struct AttachedSoundUpdate {
    /// The object the sound is bound to.
    object_id: ObjectKey,
    /// The sound asset, or nil for "no sound".
    sound_id: Uuid,
    /// The object owner's id — one of the two ids a mute can name.
    owner_id: Uuid,
    /// The linear gain in `[0.0, 1.0]`.
    gain: f32,
    /// The playback flags (loop / sync / queue / stop).
    flags: sl_client_bevy::SoundFlags,
    /// The cutoff radius in metres, when the source states one.
    cutoff_radius: Option<f32>,
    /// The wall-clock time ([`Time::elapsed_secs`]) of the frame ingesting this.
    now: f32,
}

/// Apply one [`AttachedSoundUpdate`] to the attached-sound state — the single
/// place both sources funnel through, as the reference viewer funnels both into
/// `LLViewerObject::setAttachedSound`.
///
/// A nil sound is *not* unconditionally a stop: the reference clears a looping
/// source (it would otherwise run forever) and honours an explicit `STOP`, but
/// leaves a one-shot that is still playing to finish, so an ordinary object
/// update for a prim that has no looping sound does not cut off the
/// `llPlaySound` it was just told to play. The one place this deliberately
/// departs from the reference is a `STOP` arriving *with* a sound id: the
/// reference's null check returns before it looks at the flag, so it would
/// start the sound instead. Nothing sends that (OpenSim's `StopSound` nils the
/// id), and starting a sound named by a message that says STOP is not a
/// reading worth reproducing.
/// Returns the clip the caller should warm in the [`SoundCache`], or [`None`]
/// when this update starts nothing (a stop, a mute, a blacklist).
fn apply_attached_sound(
    sounds: &mut WorldSounds,
    mutes: &MuteModel,
    derender: &crate::world_api::DerenderList,
    update: AttachedSoundUpdate,
) -> Option<AssetKey> {
    let AttachedSoundUpdate {
        object_id,
        sound_id,
        owner_id,
        gain,
        flags,
        cutoff_radius,
        now,
    } = update;
    if sound_id.is_nil() || flags.is_stop() {
        let stop = flags.is_stop()
            || sounds
                .attached
                .get(&object_id)
                .is_some_and(|attached| attached.looped);
        if stop
            && let Some(previous) = sounds.attached.remove(&object_id)
            && let Some(voice) = previous.voice
        {
            sounds.stopping.push(voice);
        }
        return None;
    }
    if muted(mutes, owner_id, object_id.uuid())
        || derender.blacklists(sound_id, DerenderKind::Sound)
    {
        return None;
    }
    let sound = AssetKey::from(sound_id);
    let looped = flags.is_loop();
    match sounds.attached.get_mut(&object_id) {
        // Same sound on the same object: just adopt the new gain / loop flag /
        // radius, keeping the running voice time-coherent. This is also what
        // makes the object-update path cheap — a moving prim re-states its
        // looping sound on every full update, and the loop must not restart.
        Some(existing) if existing.sound == sound => {
            existing.gain = gain;
            existing.looped = looped;
            if cutoff_radius.is_some() {
                existing.cutoff_radius = cutoff_radius;
            }
        }
        // A different sound replaces the old one: stop the old voice and start
        // fresh.
        _replaced => {
            if let Some(previous) = sounds.attached.insert(
                object_id,
                AttachedSoundVoice {
                    sound,
                    gain,
                    looped,
                    cutoff_radius,
                    voice: None,
                    seen: now,
                },
            ) && let Some(voice) = previous.voice
            {
                sounds.stopping.push(voice);
            }
        }
    }
    Some(sound)
}

/// Turn the ingested intent into mixer voices each frame: stop the voices flagged
/// for removal, start any one-shot / attached sound whose clip has decoded, keep
/// attached voices on their object and at their current gain, and reap attached
/// sounds whose object is gone or whose one-shot went stale.
pub(crate) fn drive_world_sounds(
    mixer: Option<NonSendMut<Mixer>>,
    time: Res<Time>,
    cache: Res<SoundCache>,
    mut sounds: ResMut<WorldSounds>,
    state: Res<ObjectState>,
    globals: Query<&GlobalTransform>,
    parcel: ParcelAudibility,
) {
    let Some(mut mixer) = mixer else {
        // No audio device: do not let intent accumulate unboundedly.
        sounds.pending_oneshots.clear();
        sounds.stopping.clear();
        return;
    };

    for voice in sounds.stopping.drain(..) {
        mixer.stop_voice(voice);
    }

    let now = time.elapsed_secs();
    realize_oneshots(&mut mixer, &cache, &mut sounds, now);
    drive_attached(
        &mut mixer,
        &cache,
        &mut sounds,
        &state,
        &globals,
        &parcel,
        now,
    );
}

/// Whether an attached sound on an object at Bevy scene position `scene` is
/// audible under the parcel-local clamp: the object's scene position is mapped
/// back to region-local coordinates in the agent's region (attached sounds the
/// agent hears are almost always in-region; a genuinely cross-region object then
/// reads as "outside the agent's parcel", which is the safe answer). Without a
/// known region there is no clamp.
fn scene_audible(parcel: &ParcelAudibility, state: &ObjectState, scene: Vec3) -> bool {
    let Some(region) = parcel.agent_region() else {
        return true;
    };
    let offset = region_offset_bevy(region, state.origin());
    // Component-wise (a whole-`Vec3` `-` trips `arithmetic_side_effects`).
    let local = bevy_to_sl_vec(Vec3::new(
        scene.x - offset.x,
        scene.y - offset.y,
        scene.z - offset.z,
    ));
    parcel.audible(region, local.x, local.y)
}

/// Play every pending one-shot whose clip is ready, drop the ones whose asset
/// turned out unavailable or that waited too long, and keep the rest.
fn realize_oneshots(mixer: &mut Mixer, cache: &SoundCache, sounds: &mut WorldSounds, now: f32) {
    let mut still_pending = Vec::new();
    for pending in std::mem::take(&mut sounds.pending_oneshots) {
        if let Some(clip) = cache.clip(pending.sound) {
            let _voice = mixer.play_spatial(
                clip,
                SpatialParams {
                    bus: Bus::Sfx,
                    gain: pending.gain,
                    importance: Importance::OneShot,
                    looped: false,
                    position: pending.position.to_array(),
                },
            );
        } else if cache.is_unavailable(pending.sound)
            || now - pending.enqueued > ONESHOT_MAX_WAIT_SECONDS
        {
            // Failed to fetch, or too late to matter — drop it.
        } else {
            still_pending.push(pending);
        }
    }
    sounds.pending_oneshots = still_pending;
}

/// Keep each attached sound playing on its object: start it once the clip is
/// ready, follow the object's world position, apply the current gain, and remove
/// it when the object is gone or a non-looping sound has finished.
fn drive_attached(
    mixer: &mut Mixer,
    cache: &SoundCache,
    sounds: &mut WorldSounds,
    state: &ObjectState,
    globals: &Query<&GlobalTransform>,
    parcel: &ParcelAudibility,
    now: f32,
) {
    let listener = Vec3::from_array(mixer.listener().position());
    let mut finished: Vec<ObjectKey> = Vec::new();
    for (&object_id, attached) in &mut sounds.attached {
        // Resolve the object's current world position. A missing entity is not
        // yet a removal: a looping sound arrives *on* the object's own update,
        // and the entity that update spawns is not tracked until its deferred
        // build lands. So silence the voice and keep waiting — until
        // `ATTACHED_ORPHAN_SECONDS` say the object is never coming.
        let Some(entity) = state.entity_of(object_id) else {
            if let Some(voice) = attached.voice.take() {
                mixer.stop_voice(voice);
            }
            if now - attached.seen > ATTACHED_ORPHAN_SECONDS {
                finished.push(object_id);
            }
            continue;
        };
        attached.seen = now;
        let position = globals
            .get(entity)
            .map(|transform| transform.translation())
            .unwrap_or_default();

        // Parcel-local clamp: an inaudible attached sound is driven to silence
        // (gain 0) rather than stopped, so it stays time-coherent and comes back
        // when the agent re-enters the parcel. The object update's own cutoff
        // radius (the reference's `mSoundCutOffRadius`) is the same kind of
        // gate, and is applied the same way.
        let effective_gain = if scene_audible(parcel, state, position)
            && within_cutoff(attached.cutoff_radius, listener, position)
        {
            attached.gain
        } else {
            0.0
        };

        match attached.voice {
            None => {
                if let Some(clip) = cache.clip(attached.sound) {
                    attached.voice = mixer.play_spatial(
                        clip,
                        SpatialParams {
                            bus: Bus::Sfx,
                            gain: effective_gain,
                            importance: Importance::Attached,
                            looped: attached.looped,
                            position: position.to_array(),
                        },
                    );
                } else if cache.is_unavailable(attached.sound) {
                    finished.push(object_id);
                }
            }
            Some(voice) => {
                if mixer.is_playing(voice) {
                    mixer.set_voice_position(voice, position.to_array());
                    mixer.set_voice_gain(voice, effective_gain);
                } else {
                    // A non-looping attached sound ran to its end (or the mixer
                    // evicted it under source pressure): forget it.
                    attached.voice = None;
                    if !attached.looped {
                        finished.push(object_id);
                    }
                }
            }
        }
    }
    for object_id in finished {
        let _removed = sounds.attached.remove(&object_id);
    }
}

/// Whether a source at `position` is inside its own cutoff radius, measured
/// from the listener's ears — the reference viewer's
/// `LLAudioSource::checkCutOffRadius`. A source that states no radius is
/// audible at any distance the mixer's rolloff still resolves.
fn within_cutoff(radius: Option<f32>, listener: Vec3, position: Vec3) -> bool {
    radius.is_none_or(|radius| listener.distance(position) <= radius)
}

/// Whether a sound from `owner` on `object` is muted (either the owner or the
/// object itself is on the agent's mute list) — honouring the per-entry
/// **object-sounds exception**, so a mute whose "Block Object Sounds" toggle
/// is off still lets that source be heard (the reference's
/// `LLMute::flagObjectSounds`).
fn muted(mutes: &MuteModel, owner: Uuid, object: Uuid) -> bool {
    mutes.is_muted_aspect(owner, MuteFlags::ALLOW_OBJECT_SOUNDS)
        || mutes.is_muted_aspect(object, MuteFlags::ALLOW_OBJECT_SOUNDS)
}

/// The in-world-sounds plugin: the `WorldSounds` state, the event ingest, and
/// the per-frame drive that plays / follows / reaps the voices. The drive runs
/// after the ingest so a sound triggered this frame is considered the same frame.
#[derive(Debug)]
pub struct WorldSoundsPlugin;

impl Plugin for WorldSoundsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldSounds>()
            .add_message::<CollisionSoundQueued>()
            .add_systems(Startup, register_world_sound_settings)
            .add_systems(
                Update,
                (ingest_world_sound_events, drive_world_sounds).chain(),
            );
    }
}

/// Startup: declare this module's persisted settings.
fn register_world_sound_settings(settings: Option<ResMut<ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    register_settings(&mut settings);
}

/// Declare this module's persisted settings (split from the Startup system so
/// tests can register on a bare store).
fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        AUDIO_SECTION,
        SETTING_COLLISION_SOUNDS,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-EnableCollisionSounds",
    );
    settings.register_in(
        AUDIO_SECTION,
        SETTING_GESTURE_SOUNDS,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-EnableGestureSounds",
    );
}

/// Whether a `SoundTrigger` from `object` owned by `owner` is another
/// resident's gesture sound: the avatar is its own object, and it is not the
/// agent (`agent`, unknown before login).
fn is_others_gesture_sound(object: Uuid, owner: Uuid, agent: Option<Uuid>) -> bool {
    object == owner && Some(owner) != agent
}

/// Whether other residents' gesture sounds play (a missing settings resource
/// or entry reads as the on default).
fn gesture_sounds_enabled(settings: Option<&ViewerSettings>) -> bool {
    settings.is_none_or(|settings| {
        settings
            .store()
            .get_bool(SETTING_GESTURE_SOUNDS)
            .unwrap_or(true)
    })
}

/// Whether the grid's material collision sounds play (a missing settings
/// resource or entry reads as the on default).
fn collision_sounds_enabled(settings: Option<&ViewerSettings>) -> bool {
    settings.is_none_or(|settings| {
        settings
            .store()
            .get_bool(SETTING_COLLISION_SOUNDS)
            .unwrap_or(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_audio::MixerConfig;

    /// The error a test bubbles a missing fixture entry out through.
    type TestError = Box<dyn core::error::Error>;

    /// The collision-sound gate: on by default (including with no settings
    /// resource at all), off only when the stored setting says so.
    #[test]
    fn collision_gate_predicate() {
        assert!(collision_sounds_enabled(None), "no settings resource: on");
        let mut settings =
            crate::settings::ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
        register_settings(&mut settings);
        assert!(collision_sounds_enabled(Some(&settings)), "default: on");
        settings.set(
            sl_settings::Scope::Global,
            SETTING_COLLISION_SOUNDS,
            sl_settings::SettingValue::Bool(false),
        );
        assert!(!collision_sounds_enabled(Some(&settings)), "stored off");
    }

    /// Another resident's gesture sound is one whose object is its owner, and
    /// the agent's own never is; the gate is on by default.
    #[test]
    fn gesture_sound_gate() {
        let (agent, other, prim) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        assert!(is_others_gesture_sound(other, other, Some(agent)));
        assert!(!is_others_gesture_sound(agent, agent, Some(agent)));
        assert!(!is_others_gesture_sound(prim, other, Some(agent)));
        let mut settings =
            crate::settings::ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
        register_settings(&mut settings);
        assert!(gesture_sounds_enabled(Some(&settings)), "default: on");
        settings.set(
            sl_settings::Scope::Global,
            SETTING_GESTURE_SOUNDS,
            sl_settings::SettingValue::Bool(false),
        );
        assert!(!gesture_sounds_enabled(Some(&settings)), "stored off");
    }

    /// A sound is muted when its owner or its object is on the mute list —
    /// unless that entry carries the object-sounds exception.
    #[test]
    fn muted_covers_owner_and_object() {
        /// A blanket mute of `id` (no aspect exceptions).
        fn blanket(id: Uuid) -> sl_client_bevy::MuteEntry {
            sl_client_bevy::MuteEntry {
                id,
                name: String::new(),
                mute_type: sl_client_bevy::MuteType::Object,
                flags: MuteFlags::default(),
            }
        }

        let mut mutes = MuteModel::default();
        let owner = Uuid::from_u128(1);
        let object = Uuid::from_u128(2);
        let other = Uuid::from_u128(3);
        assert!(!muted(&mutes, owner, object));
        mutes.note_mute(blanket(owner));
        assert!(muted(&mutes, owner, object), "owner muted");
        assert!(!muted(&mutes, other, object), "unrelated owner not muted");
        mutes.note_mute(blanket(object));
        mutes.note_unmute(owner, "");
        assert!(muted(&mutes, owner, object), "object muted");

        // The object-sounds exception un-mutes just the sound.
        mutes.note_mute(sl_client_bevy::MuteEntry {
            flags: MuteFlags(MuteFlags::ALLOW_OBJECT_SOUNDS),
            ..blanket(object)
        });
        assert!(!muted(&mutes, owner, object), "object-sounds exception");
    }

    /// An app that runs the trigger intake alone, with collision sounds
    /// switched as `enabled` says, and counts the collision sounds it queues.
    fn intake(enabled: bool) -> App {
        let mut settings =
            crate::settings::ViewerSettings::from_store_for_test(sl_settings::SettingsStore::new());
        register_settings(&mut settings);
        settings.set(
            sl_settings::Scope::Global,
            SETTING_COLLISION_SOUNDS,
            sl_settings::SettingValue::Bool(enabled),
        );
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<CollisionSoundQueued>()
            .init_resource::<Time>()
            .init_resource::<WorldSounds>()
            .insert_resource(SoundCache::new(
                sl_viewer_platform::paths::ViewerPaths::none().asset_cache("soundcache"),
            ))
            .init_resource::<ObjectState>()
            .init_resource::<MuteModel>()
            .init_resource::<SlParcelOverlay>()
            .init_resource::<SlAgentParcel>()
            .init_resource::<SlIdentity>()
            .init_resource::<crate::world_api::DerenderList>()
            .insert_resource(settings)
            .add_systems(Update, ingest_world_sound_events);
        app
    }

    /// A `SoundTrigger` of `sound` from an object in region 0.
    fn trigger(sound: Uuid) -> SlEvent {
        SlEvent(SlSessionEvent::SoundTrigger {
            sound_id: sound,
            owner_id: Uuid::from_u128(1),
            object_id: ObjectKey::from(Uuid::from_u128(2)),
            parent_id: None,
            region_handle: RegionHandle::default(),
            position: sl_client_bevy::Vector {
                x: 128.0,
                y: 128.0,
                z: 30.0,
            },
            gain: 1.0,
        })
    }

    /// Run one frame of `app` over `sounds` triggered, and return how many
    /// one-shots it queued and how many of those it counted as collisions.
    fn triggered(app: &mut App, sounds: &[Uuid]) -> (usize, usize) {
        for sound in sounds {
            let _written = app.world_mut().write_message(trigger(*sound));
        }
        app.update();
        let queued = app.world().resource::<WorldSounds>().pending_oneshots.len();
        let collisions = app
            .world()
            .resource::<Messages<CollisionSoundQueued>>()
            .iter_current_update_messages()
            .count();
        (queued, collisions)
    }

    /// A material collision sound the grid triggers is played while
    /// collision sounds are on and dropped while they are off, on either
    /// grid's table; any other sound — a script's, or OpenSim's one
    /// prim-on-terrain sound, which the reference's tables leave out — plays
    /// either way.
    #[test]
    fn the_grids_collision_sounds_follow_the_setting() {
        let second_life_wood = uuid::uuid!("063c97d3-033a-4e9b-98d8-05c8074922cb");
        let opensim_wood = uuid::uuid!("be7295c0-a158-11e1-b3dd-0803203c9a66");
        let opensim_terrain = uuid::uuid!("be7295c0-a158-11e1-b3dd-0807200c9a66");
        let scripted = Uuid::from_u128(0x5c);
        assert!(is_collision_sound(second_life_wood));
        assert!(is_collision_sound(opensim_wood));
        assert!(!is_collision_sound(opensim_terrain));
        assert!(!is_collision_sound(scripted));

        let sounds = [second_life_wood, opensim_wood, opensim_terrain, scripted];
        assert_eq!(triggered(&mut intake(true), &sounds), (4, 2), "on");
        assert_eq!(triggered(&mut intake(false), &sounds), (2, 0), "off");
    }

    /// The table holds each grid's 28 material pairs once.
    #[test]
    fn the_collision_table_holds_each_pair_once() {
        let distinct: std::collections::HashSet<Uuid> = COLLISION_SOUNDS.into_iter().collect();
        assert_eq!(distinct.len(), COLLISION_SOUNDS.len());
        assert!(!distinct.contains(&Uuid::nil()));
    }

    /// `realize_oneshots` drops a one-shot older than the cutoff (its moment has
    /// passed) and keeps a fresh one still waiting on its clip. Without a device
    /// the mixer plays nothing, so this exercises the drop / keep partition.
    #[test]
    fn stale_oneshot_is_dropped() {
        let Ok(mut mixer) = Mixer::new(&MixerConfig::default()) else {
            unreachable!("mixer graph builds without a device")
        };
        let cache = SoundCache::new(
            sl_viewer_platform::paths::ViewerPaths::none().asset_cache("soundcache"),
        );
        let mut sounds = WorldSounds::default();
        // One old (enqueued at t=0), one fresh (t=10), evaluated at now=10.
        sounds.pending_oneshots.push(PendingOneShot {
            sound: AssetKey::from(Uuid::from_u128(3)),
            position: Vec3::ZERO,
            gain: 1.0,
            enqueued: 0.0,
        });
        sounds.pending_oneshots.push(PendingOneShot {
            sound: AssetKey::from(Uuid::from_u128(4)),
            position: Vec3::ZERO,
            gain: 1.0,
            enqueued: 10.0,
        });
        realize_oneshots(&mut mixer, &cache, &mut sounds, 10.0);
        assert_eq!(
            sounds.pending_oneshots.len(),
            1,
            "the fresh one-shot survives, the stale one is dropped"
        );
    }

    /// The parcel-local (`SOUND_LOCAL`) audibility rule: own parcel is always
    /// heard; a sound-local agent parcel hears nothing outside it; a sound-local
    /// source parcel is not heard from outside; anything else is audible.
    #[test]
    fn parcel_local_audibility_rule() {
        // The whole three-boolean truth table
        // (in_agent_parcel, agent_parcel_sound_local, source_sound_local).
        let table = [
            // In the agent's own parcel: always heard, whatever the flags say.
            ((true, false, false), true),
            ((true, false, true), true),
            ((true, true, false), true),
            ((true, true, true), true),
            // Outside, neither is sound-local: heard.
            ((false, false, false), true),
            // Outside, the source parcel is sound-local: not heard.
            ((false, false, true), false),
            // Outside, the agent's parcel is sound-local: nothing external is
            // heard, whatever the source parcel says.
            ((false, true, false), false),
            ((false, true, true), false),
        ];
        for ((own, agent_local, source_local), expected) in table {
            assert_eq!(
                audible_from_flags(own, agent_local, source_local),
                expected,
                "in_agent_parcel={own} agent_sound_local={agent_local} \
                 source_sound_local={source_local}"
            );
        }
    }

    /// A different sound on the same object replaces the entry, and the old entry
    /// (whose voice, if any, must be stopped) is returned by the insert. A STOP
    /// removes it entirely.
    #[test]
    fn attached_replace_and_remove() {
        let mut sounds = WorldSounds::default();
        let object = ObjectKey::from(Uuid::from_u128(1));
        let first = AssetKey::from(Uuid::from_u128(2));
        let second = AssetKey::from(Uuid::from_u128(3));
        let _prev = sounds.attached.insert(
            object,
            AttachedSoundVoice {
                sound: first,
                gain: 1.0,
                looped: true,
                cutoff_radius: None,
                voice: None,
                seen: 0.0,
            },
        );
        let replaced = sounds.attached.insert(
            object,
            AttachedSoundVoice {
                sound: second,
                gain: 0.5,
                looped: true,
                cutoff_radius: None,
                voice: None,
                seen: 0.0,
            },
        );
        assert_eq!(
            replaced.map(|voice| voice.sound),
            Some(first),
            "the previous entry is returned so its voice can be stopped"
        );
        let _removed = sounds.attached.remove(&object);
        assert!(
            sounds.attached.is_empty(),
            "STOP forgets the object's sound"
        );
    }

    /// One `AttachedSoundUpdate` with the fixture ids, so a test states only
    /// the fields it is about.
    fn update(sound_id: Uuid, flags: u8, radius: Option<f32>) -> AttachedSoundUpdate {
        AttachedSoundUpdate {
            object_id: ObjectKey::from(Uuid::from_u128(1)),
            sound_id,
            owner_id: Uuid::from_u128(9),
            gain: 1.0,
            flags: sl_client_bevy::SoundFlags(flags),
            cutoff_radius: radius,
            now: 0.0,
        }
    }

    /// Apply one update to `sounds` with no mutes and nothing blacklisted.
    fn apply(sounds: &mut WorldSounds, update: AttachedSoundUpdate) -> Option<AssetKey> {
        apply_attached_sound(
            sounds,
            &MuteModel::default(),
            &crate::world_api::DerenderList::default(),
            update,
        )
    }

    /// The object-update path is what carries a **looping** sound, and it is
    /// the only path an avatar arriving after the loop started has: the fields
    /// start the sound, restating them does not restart it, and the nil-plus-
    /// `STOP` an `llStopSound` sends ends it.
    #[test]
    fn object_update_fields_start_and_stop_a_loop() -> Result<(), TestError> {
        let object = ObjectKey::from(Uuid::from_u128(1));
        let clip = Uuid::from_u128(0x50);
        let mut sounds = WorldSounds::default();

        let warmed = apply(
            &mut sounds,
            update(clip, sl_client_bevy::SoundFlags::LOOP, Some(20.0)),
        );
        assert_eq!(warmed, Some(AssetKey::from(clip)), "the clip is warmed");
        let started = sounds
            .attached
            .get(&object)
            .ok_or("the loop is not tracked")?;
        assert!(started.looped, "the LOOP flag survived");
        assert_eq!(started.cutoff_radius, Some(20.0));

        // A moving prim re-states its sound on every full update; that must
        // adopt the new gain in place rather than replace the entry (a restart
        // would stutter the loop every frame). A replacement would reset the
        // entry's fields to the update's, so a marker in one of them shows
        // which branch ran.
        sounds
            .attached
            .get_mut(&object)
            .ok_or("the loop stopped being tracked")?
            .seen = 123.0;
        let _warmed = apply(
            &mut sounds,
            update(clip, sl_client_bevy::SoundFlags::LOOP, Some(20.0)),
        );
        assert_eq!(
            sounds.attached.get(&object).map(|attached| attached.seen),
            Some(123.0),
            "restating the same looping sound must keep the running voice"
        );
        assert!(sounds.stopping.is_empty(), "and must stop nothing");

        // `llStopSound`: OpenSim nils the id and sets STOP on the object update.
        let warmed = apply(
            &mut sounds,
            update(Uuid::nil(), sl_client_bevy::SoundFlags::STOP, None),
        );
        assert_eq!(warmed, None, "a stop warms nothing");
        assert!(sounds.attached.is_empty(), "the loop is forgotten");
        Ok(())
    }

    /// An ordinary object update for a prim with no sound must not cut off the
    /// one-shot an `AttachedSound` just started — only a looping source (which
    /// would otherwise run forever) is cleared by a nil sound, as the reference
    /// viewer's `setAttachedSound` does.
    #[test]
    fn a_soundless_object_update_leaves_a_one_shot_alone() -> Result<(), TestError> {
        let object = ObjectKey::from(Uuid::from_u128(1));
        let clip = Uuid::from_u128(0x51);
        let mut sounds = WorldSounds::default();

        let _warmed = apply(&mut sounds, update(clip, 0, None));
        assert_eq!(
            sounds.attached.get(&object).map(|attached| attached.looped),
            Some(false),
            "no LOOP flag: a one-shot"
        );

        let _warmed = apply(&mut sounds, update(Uuid::nil(), 0, None));
        assert!(
            sounds.attached.contains_key(&object),
            "a soundless update leaves a playing one-shot to finish"
        );

        // The same update against a *looping* source does clear it.
        sounds
            .attached
            .get_mut(&object)
            .ok_or("the one-shot stopped being tracked")?
            .looped = true;
        let _warmed = apply(&mut sounds, update(Uuid::nil(), 0, None));
        assert!(
            sounds.attached.is_empty(),
            "a nil sound clears a loop, which would otherwise never end"
        );
        Ok(())
    }

    /// The object update's `Radius` gates by distance from the ears (the
    /// reference's `checkCutOffRadius`); a source that states none is audible
    /// wherever the rolloff still reaches.
    #[test]
    fn cutoff_radius_gates_by_listener_distance() {
        let ears = Vec3::ZERO;
        assert!(within_cutoff(None, ears, Vec3::new(500.0, 0.0, 0.0)));
        assert!(within_cutoff(Some(20.0), ears, Vec3::new(19.0, 0.0, 0.0)));
        assert!(!within_cutoff(Some(20.0), ears, Vec3::new(21.0, 0.0, 0.0)));
    }
}
