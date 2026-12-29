//! State probes: what a viewer reports about the state a test asserts on that
//! is not one widget — the conversations, the notifications, the status bar,
//! the own agent, the environment drawn, the selection, the inventory, the logs
//! of what happened and whether the scene has settled.
//!
//! Every readout is read from a model the viewer already keeps, never scraped
//! from the widgets that draw it.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Which conversation a transcript belongs to.
///
/// In JSON the kind is a tag beside the id: `{"kind":"nearby"}`,
/// `{"kind":"direct","id":"…"}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ConversationRef {
    /// Local chat: everyone and everything in earshot.
    Nearby,
    /// A one-to-one instant message session, by the other resident's agent id.
    Direct(Uuid),
    /// A group's chat session, by the group id.
    Group(Uuid),
    /// An ad-hoc conference, by its session id.
    Conference(Uuid),
}

/// Who spoke a transcript line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerKind {
    /// A resident's avatar, the own one included.
    Agent,
    /// An in-world object.
    Object,
    /// The region or the grid.
    System,
}

/// How a line of local chat was said.
///
/// The simulator does not say which channel a heard line was on: what reaches
/// a viewer is public chat (channel 0) or one of the kinds only a script uses
/// ([`Owner`](Self::Owner), [`Direct`](Self::Direct), [`Region`](Self::Region),
/// [`Debug`](Self::Debug)). The channel of a line the own agent *said* is in
/// the outbound command it was sent with ([`LogStream::Command`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    /// A whisper (10 m).
    Whisper,
    /// Ordinary speech (20 m).
    Normal,
    /// A shout (100 m).
    Shout,
    /// Region-wide (`llRegionSay`).
    Region,
    /// From an object to its owner only (`llOwnerSay`).
    Owner,
    /// From an object to this agent only (`llRegionSayTo`).
    Direct,
    /// The script debug channel.
    Debug,
    /// A chat type byte the viewer does not name.
    Other(u8),
}

/// One line of a transcript, as the conversation shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptLine {
    /// Whether the own agent said it.
    pub own: bool,
    /// The speaker's name as the transcript shows it (a resident's legacy
    /// name, an object's name).
    pub speaker: String,
    /// The speaker's id: an agent id, an object id; absent for the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_id: Option<Uuid>,
    /// What kind of thing spoke.
    pub speaker_kind: SpeakerKind,
    /// How it was said, for local chat; absent for an instant message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_kind: Option<ChatKind>,
    /// What was said.
    pub text: String,
}

/// One conversation: its transcript and how much of it is unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationReadout {
    /// Which conversation this is.
    pub conversation: ConversationRef,
    /// Lines that arrived while it was not the one shown.
    pub unread: u32,
    /// The lines of this session, oldest first. Lines recalled from an earlier
    /// session's log are not among them.
    pub lines: Vec<TranscriptLine>,
}

/// A button a notification offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferedButton {
    /// The name its response carries — locale-independent, what a test
    /// answers with.
    pub name: String,
    /// The label as the user reads it, in the viewer's current locale.
    pub label: String,
    /// Whether it is the choice Enter and expiry take.
    pub default: bool,
}

/// One notification the viewer raised: a toast, an alert, a modal dialog.
///
/// Its buttons are also nodes of the semantic UI while it is shown, so a test
/// answers it with a locator like any other button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationReadout {
    /// The viewer's id for it, unique within the session.
    pub id: u64,
    /// The catalogue template it was raised from — locale-independent.
    pub template: String,
    /// Its text as the user reads it.
    pub text: String,
    /// The buttons it offers, in the order it shows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<OfferedButton>,
    /// Whether it is on screen (or queued to be) now.
    pub live: bool,
    /// The button it was answered with, once it was; absent while live and for
    /// one that expired or was dismissed without a choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<String>,
}

/// A wall-clock time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ClockTime {
    /// The hour, `0..24`.
    pub hour: u8,
    /// The minute, `0..60`.
    pub minute: u8,
}

/// What the status bar reports, read from the models it is drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReadout {
    /// The current region's name, once the region handshake completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// The name of the parcel the agent stands on, once known and when it has
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parcel: Option<String>,
    /// The L$ balance, once the grid said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<i64>,
    /// Second Life Time (US Pacific) now.
    pub time: ClockTime,
}

/// A region the agent is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionReadout {
    /// The region's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The region's handle: its grid position, south-west corner in metres,
    /// `x` in the high 32 bits.
    pub handle: u64,
    /// The region's id, once the handshake stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
}

/// Where a teleport is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TeleportState {
    /// No teleport since login, or the last one's progress is no longer shown.
    Idle,
    /// Asked for; the grid has not answered yet.
    Requested,
    /// The simulator is reporting progress.
    InProgress,
    /// The destination answered; the handover to it is underway.
    Arriving,
    /// It arrived.
    Succeeded,
    /// It failed; the agent is still where it was.
    Failed {
        /// The reason the grid gave (or the viewer's, for its own watchdog).
        reason: String,
        /// Further detail the grid attached, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

/// The own agent's teleport, as the viewer's progress display tracks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeleportReadout {
    /// Where it is.
    #[serde(flatten)]
    pub state: TeleportState,
    /// Where it goes, as the surface that started it named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// The simulator's last progress message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Whether the viewer judged it slow.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub stalled: bool,
}

/// How the camera is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraView {
    /// Behind and above the avatar, orbiting it.
    ThirdPerson,
    /// Through the avatar's eyes.
    Mouselook,
    /// Free flight, detached from the avatar.
    Flycam,
}

/// The own agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentReadout {
    /// The agent id, once logged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<Uuid>,
    /// The region the agent is in, once the handshake completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<RegionReadout>,
    /// Where the agent stands, in region-local metres (Second Life axes), once
    /// known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 3]>,
    /// The object the agent sits on, by full id; absent when standing or
    /// sitting on the ground.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seated_on: Option<Uuid>,
    /// The teleport, where the viewer tracks one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teleport: Option<TeleportReadout>,
    /// How the camera is driven, where the viewer has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<CameraView>,
    /// The heading the own avatar faces, in radians about the Second Life up
    /// axis counter-clockwise from east (north is π/2), wrapped to `-π..=π` —
    /// the viewer's own heading, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<f32>,
    /// Where the camera's eye is, in region-local metres (Second Life axes)
    /// of the agent's region, once the viewer draws one — what a test reads
    /// to see the camera framed somewhere, or brought back behind the avatar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_eye: Option<[f32; 3]>,
    /// The land height under the agent, in metres — what the viewer's avatar
    /// ground floor stands it on: the region's streamed ground, or, before
    /// that has arrived, the ground the viewer kept from an earlier session.
    /// Absent while the viewer knows no ground there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground_height: Option<f32>,
    /// The collision (foot) plane the grid last reported under the own
    /// avatar, as `[nx, ny, nz, w]` with `n · p = w` in region-local Second
    /// Life axes — the surface the simulator says the avatar rests on, a prim
    /// floor included, which the viewer stands the avatar and its feet on.
    /// Absent before the avatar is drawn, or when the last update carried
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foot_plane: Option<[f32; 4]>,
    /// The own avatar's feet as the viewer last posed them, foot IK included;
    /// absent while the own avatar is not drawn as a posed body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feet: Option<FeetReadout>,
    /// The baked textures the viewer uploaded for its own avatar and named in
    /// its appearance, sorted — on a grid that leaves baking to the viewer,
    /// once it has published; empty where the grid bakes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published_bakes: Vec<Uuid>,
}

/// The own avatar's two feet as the viewer posed them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FeetReadout {
    /// The left foot.
    pub left: FootReadout,
    /// The right foot.
    pub right: FootReadout,
    /// How far the foot IK that plants a standing avatar's feet on the ground
    /// was applied, `0` to `1`: `1` while the avatar stands with ground
    /// under it, `0` while it walks, is in the air, or plays an animation that
    /// takes the legs from the stand.
    pub foot_ik_weight: f32,
    /// Whether the avatar plays one of the built-in stands, the motions whose
    /// legs the foot IK plants. An uploaded stand, as an animation overrider
    /// plays one, keeps its own legs (as in the reference viewer), so the
    /// weight stays `0` under it.
    #[serde(default)]
    pub standing: bool,
}

/// One of the own avatar's feet.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FootReadout {
    /// Where the posed ankle joint is, in region-local metres (Second Life
    /// axes).
    pub ankle: [f32; 3],
    /// The height of the ground the viewer found under the ankle, in metres:
    /// the higher of the land and the foot plane there. Absent when nothing
    /// is within reach below the foot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ground: Option<f32>,
}

/// What the viewer's world map knows: the regions the grid named, the items
/// it reported, and how its tiles fared.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldMapReadout {
    /// Every region the grid has named, sorted by cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<MapRegionReadout>,
    /// Every item layer the grid has reported, sorted by region and kind. A
    /// layer the map asked for and got nothing in is not here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<MapItemLayerReadout>,
    /// The tile server the map fetches from, once it resolved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile_server: Option<String>,
    /// How many tiles are decoded and drawable.
    pub tiles_ready: usize,
    /// How many tiles are still being fetched.
    pub tiles_pending: usize,
    /// How many tiles the server does not have, or failed to send.
    pub tiles_absent: usize,
}

/// The agent parcel's legacy whole-parcel media, as the viewer's player holds
/// it: what the parcel states, and whether a surface plays it on the faces
/// wearing its texture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParcelMediaReadout {
    /// The media URL, while the parcel has media that could play.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The declared MIME type (empty when unset or when there is no media).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_type: String,
    /// The texture the media replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<Uuid>,
    /// The engine a live surface runs on (`"web"` or `"video"`), `None` while
    /// nothing plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// How many faces wear the media now.
    pub faces: usize,
}

/// The realtime mirrors (hero reflection probes): whether the viewer draws
/// them, and the mirror prims it captures live.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorsReadout {
    /// Whether realtime mirrors are on (`RenderMirrors`).
    pub enabled: bool,
    /// The mirrors bound to a capture rig, nearest first as they were ranked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<MirrorReadout>,
}

/// One mirror prim the viewer captures live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorReadout {
    /// The mirror prim's full id.
    pub full_id: Uuid,
    /// How many times its cube has been re-rendered since it was bound — it
    /// climbs every frame (or every update-rate frames) while it is live.
    pub captures: u64,
}

/// The particle sources the viewer simulates, each with what its cloud has
/// drawn since it was seeded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticlesReadout {
    /// One per source object the viewer knows by its full id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clouds: Vec<ParticleCloudReadout>,
}

/// One particle source's cloud.
///
/// A steady stream, whose particles outlive the gap between its bursts, keeps
/// one `cloud`, never `emptied` and never `restarts` while its system stays the
/// same, however many object updates repeat it: a climb in either count, or a
/// new `cloud` for the same source, is the stream flickering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticleCloudReadout {
    /// The source object's full id.
    pub full_id: Uuid,
    /// The cloud's render entity, as an opaque number: a source whose cloud
    /// was retired and seeded again has a new one.
    pub cloud: u64,
    /// The live particles it holds now.
    pub live: usize,
    /// Whether it is drawn now.
    pub shown: bool,
    /// The frames it has drawn live particles in.
    pub shown_frames: u64,
    /// How often it went from live particles to none.
    pub emptied: u32,
    /// How often a re-tuned particle system restarted its emitter.
    pub restarts: u32,
}

/// The faces that wear a glTF render material, each with where its material
/// asset stands and what the face draws.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialsReadout {
    /// One per face, on objects the viewer knows by their full id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<MaterialFaceReadout>,
}

/// The ambient wind noise: what the viewer hears the wind as, and why. All of
/// it is computed whether or not an audio device is open; `playing` says
/// whether one is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WindReadout {
    /// Whether the wind is to be heard: the agent flies above the water.
    pub heard: bool,
    /// How far the wind has faded in, `0` silent to `1` full; it moves over
    /// two seconds towards `1` while `heard` and towards `0` otherwise.
    pub fade: f32,
    /// The region's own (east, north) wind at the agent, in metres per second,
    /// once the region has sent its wind field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_wind: Option<[f32; 2]>,
    /// The apparent wind in the agent's frame (forward, left, up), in metres
    /// per second: the region's wind scaled by `AudioLevelWind`, less the
    /// agent's own velocity.
    pub apparent: [f32; 3],
    /// The gain the wind noise glides towards.
    pub gain: f32,
    /// The filter centre frequency it glides towards, in Hz.
    pub frequency: f32,
    /// The share of it the right ear gets, `0` all left to `1` all right.
    pub pan_right: f32,
    /// Whether the mixer plays it: an audio device is open.
    pub playing: bool,
}

/// What the avatars and animesh in view are playing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimationsReadout {
    /// Each avatar in view with a rendered body, by its agent id, in id order.
    pub avatars: Vec<AnimatedReadout>,
    /// Each animesh with a control avatar, by its root object's full id, in id
    /// order.
    pub animesh: Vec<AnimatedReadout>,
}

/// One avatar or animesh and what it plays, the most recently activated
/// animation first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimatedReadout {
    /// The agent's id, or the animesh root's full id.
    pub id: Uuid,
    /// What it plays, the most recently activated first.
    pub animations: Vec<PlayingAnimationReadout>,
}

/// One animation an avatar or animesh plays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayingAnimationReadout {
    /// The animation's asset id.
    pub id: Uuid,
    /// The simulator's sequence number for it; a change means it restarted.
    pub sequence: i32,
    /// Seconds since it started, on the clock it is sampled at.
    pub time: f32,
    /// Its length in seconds, once its asset has decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
    /// Whether it loops, once its asset has decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looping: Option<bool>,
    /// Whether it is easing out.
    pub stopping: bool,
}

/// One face's glTF render material.
///
/// A material that arrived and is drawn reads `decoded` with `loaded` and a
/// `drawn` that is `pbr` with the factors of `decoded` (or of `decoded` with
/// the face's override folded on, when it is `overridden`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaterialFaceReadout {
    /// The object's full id.
    pub full_id: Uuid,
    /// The face's index.
    pub face: u8,
    /// The material asset the face names.
    pub material: Uuid,
    /// Where that asset's fetch and decode stand.
    pub load: MaterialLoad,
    /// Whether the grid layered an override on the material for this face.
    pub overridden: bool,
    /// Whether the face shows its Blinn-Phong layer instead, as it does in
    /// the Build window's Material mode.
    pub hidden: bool,
    /// The asset's own factors, once it is decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded: Option<PbrFactors>,
    /// What the face's material draws, while it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<DrawnMaterial>,
}

/// Where a material asset's fetch and decode stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialLoad {
    /// Fetched and decoded.
    Loaded,
    /// Being fetched or decoded, or waiting for the grid's asset service.
    Loading,
    /// The fetch or the decode failed.
    Unavailable,
    /// Nobody asked for it.
    Unrequested,
}

/// A glTF material's scalar factors.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PbrFactors {
    /// The base colour, linear RGBA.
    pub base_color: [f32; 4],
    /// The metallic factor.
    pub metallic: f32,
    /// The roughness factor.
    pub roughness: f32,
}

/// What a face's material draws.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrawnMaterial {
    /// Whether the face shader draws it as a PBR material, not a Blinn-Phong
    /// one.
    pub pbr: bool,
    /// The factors it draws with.
    pub factors: PbrFactors,
}

/// A region the world map knows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRegionReadout {
    /// Its name.
    pub name: String,
    /// Its grid cell, `[x, y]`.
    pub grid: [u32; 2],
}

/// One kind of item in one region of the world map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapItemLayerReadout {
    /// The grid cell of the region the items lie in, `[x, y]`.
    pub grid: [u32; 2],
    /// The item type's wire code: 6 for agent locations, 1 for telehubs, 7
    /// for land for sale.
    pub kind: u32,
    /// The items.
    pub items: Vec<MapItemReadout>,
}

/// One item of the world map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapItemReadout {
    /// Where it lies in its region, `[east, north]` in metres.
    pub at: [f64; 2],
    /// Its `Extra`: the agents counted at an agent location, a parcel's area.
    pub extra: i32,
    /// Its `Extra2`: a parcel's price, 1 for an infohub.
    pub extra2: i32,
    /// Whether the map draws it: an agent location that counts nobody is the
    /// grid's way of saying a region is empty, and is not drawn.
    pub drawn: bool,
}

/// The environment the viewer draws.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentReadout {
    /// The sky being drawn, once the viewer has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<SkyReadout>,
    /// Whether the viewer's own local sky — a preset pinned from World ▸
    /// Environment, or a script's `@setenv_*` — is drawn instead of the shared
    /// one.
    pub local_sky: bool,
    /// How far the cross-fade a manual change started has got, `0.0..=1.0`,
    /// while one runs; absent when the sky is not fading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<f32>,
    /// The water being drawn, once the viewer has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<WaterReadout>,
    /// The windows previewing what they edit over everything else — each
    /// named by its floater id, the one drawn on top last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previewing: Vec<String>,
    /// The viewer's own local environment layer, track by track: what a
    /// script's `@setenv_*` or a preset picked from the menus installed over
    /// the shared environment, and which settings asset each track came from.
    #[serde(default, skip_serializing_if = "LocalLayerReadout::is_empty")]
    pub local: LocalLayerReadout,
    /// Whether the clouds hold still (World ▸ Environment ▸ Pause Clouds).
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub clouds_paused: bool,
}

/// The local environment layer, which holds a day cycle, a fixed sky and a
/// fixed water frame independently of each other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalLayerReadout {
    /// The day cycle in force over the shared one, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<LocalTrackReadout>,
    /// The fixed sky pinned over whichever cycle is in force, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky: Option<LocalTrackReadout>,
    /// The fixed water frame pinned over whichever cycle is in force, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water: Option<LocalTrackReadout>,
}

impl LocalLayerReadout {
    /// Whether the layer holds no track: the shared environment is drawn.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.day.is_none() && self.sky.is_none() && self.water.is_none()
    }
}

/// One track of the local environment layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrackReadout {
    /// The settings' own name: the day cycle's, the sky frame's, the water
    /// frame's.
    pub name: String,
    /// The settings asset the track was loaded from, absent for settings no
    /// asset holds (a script's per-value edit, a sampled frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<Uuid>,
}

/// The water being drawn, in the settings' own units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaterReadout {
    /// The water frame's name.
    pub name: String,
    /// The underwater fog density.
    pub fog_density: f32,
}

/// The sky being drawn, in the settings' own units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyReadout {
    /// The sky frame's name.
    pub name: String,
    /// The ambient light colour, RGB.
    pub ambient: [f32; 3],
    /// The haze density.
    pub haze_density: f32,
    /// Where the sun stands: its azimuth (`0.0..TAU`, counter-clockwise from
    /// east) and its elevation above the horizon, in radians.
    pub sun: [f32; 2],
}

/// One selected object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SelectedObject {
    /// Its full id.
    pub full_id: Uuid,
    /// Its region-local id.
    pub local_id: u32,
    /// Whether it is the primary selection — the one the edit tools show.
    pub primary: bool,
}

/// Where an inventory path starts.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum InventoryRoot {
    /// The agent's own inventory.
    #[default]
    Agent,
    /// The shared library.
    Library,
}

/// One entry of an inventory folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryEntry {
    /// The folder's or item's id.
    pub id: Uuid,
    /// Its name.
    pub name: String,
    /// What it is: a folder's preferred type, an item's asset type, in the
    /// viewer's spelling (`notecard`, `object`, `current_outfit`, …).
    pub kind: String,
}

/// One inventory folder and what the viewer knows of its contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryFolderReadout {
    /// The folder's id.
    pub id: Uuid,
    /// Its name.
    pub name: String,
    /// Whether its contents have been fetched; until they are, `items` is
    /// empty whatever the folder holds.
    pub loaded: bool,
    /// Its sub-folders, by name.
    pub folders: Vec<InventoryEntry>,
    /// Its items, by name.
    pub items: Vec<InventoryEntry>,
}

/// Which of the viewer's logs an entry is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogStream {
    /// An event the session reported: something the grid said or did.
    Event,
    /// A command the viewer sent to the session: something it asked the grid.
    Command,
    /// A user interface action: a button, a menu entry, a shortcut.
    UiAction,
    /// A feedback sound the viewer raised — a radar alert, the typing chirp —
    /// whether or not it was audible.
    Sound,
}

impl LogStream {
    /// The stream's serialized spelling, used for display too.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Command => "command",
            Self::UiAction => "ui_action",
            Self::Sound => "sound",
        }
    }
}

impl fmt::Display for LogStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One entry of the viewer's event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Its sequence number: one counter over every stream, so the order of two
    /// entries is the order they were recorded in.
    pub seq: u64,
    /// Which log it is from.
    pub stream: LogStream,
    /// What it is: an event's or a command's variant name (`ChatReceived`,
    /// `Chat`), a UI action's `element.action`, a sound's name
    /// (`radar_alert`).
    pub kind: String,
    /// The whole entry as the viewer prints it, cut short past a limit.
    pub detail: String,
}

/// A read of a log from a cursor.
///
/// A log is bounded; a reader that falls further behind than it holds is told
/// how many entries it missed rather than silently skipping them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPage<T> {
    /// The entries from the cursor on, oldest first.
    pub entries: Vec<T>,
    /// The cursor for the next read: one past the last entry read.
    pub next: u64,
    /// How many entries after the cursor were dropped before this read.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dropped: u64,
}

impl<T> Default for LogPage<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            next: 0,
            dropped: 0,
        }
    }
}

/// Whether a count is zero, to leave it out of the JSON.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
const fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// How grave a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// Something went wrong that the viewer worked around.
    Warn,
    /// Something went wrong.
    Error,
}

/// One warning or error the viewer logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticLine {
    /// Its sequence number among the diagnostics.
    pub seq: u64,
    /// How grave it is.
    pub level: LogLevel,
    /// The module that logged it.
    pub target: String,
    /// The message and its fields, as the log prints them.
    pub message: String,
}

/// The warnings and errors the viewer logged.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiagnosticsReadout {
    /// How many warnings, ever.
    pub warnings: u64,
    /// How many errors, ever.
    pub errors: u64,
    /// The lines from the cursor on.
    pub lines: LogPage<DiagnosticLine>,
}

/// Whether the viewer has settled: everything the scene asked for has arrived
/// and every render pipeline is ready.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QuiescenceReadout {
    /// Whether a region handshake completed — quiet means nothing before it.
    pub region_up: bool,
    /// Whether the own avatar is in the world: its first object update (or a
    /// local teleport) has given the agent a position, the one the `Agent`
    /// probe reports. Until then nothing of the region has arrived, so
    /// nothing is outstanding either.
    pub agent_present: bool,
    /// Assets in flight or queued and decoded work not yet built, across every
    /// store; absent in a viewer with no asset stores.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outstanding: Option<u64>,
    /// The outstanding work by bucket — `<store>.<stage>` for an asset store
    /// (`textures.downloading`), the queue's name for a build queue — the
    /// empty ones left out: what a wait that never goes quiet reports.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub outstanding_by: BTreeMap<String, u64>,
    /// Render pipelines queued or compiling; absent in a viewer that does not
    /// render.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_pipelines: Option<u32>,
}

impl QuiescenceReadout {
    /// Whether the region is up, the own avatar is in it, and nothing is
    /// outstanding or compiling.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        self.region_up
            && self.agent_present
            && self.outstanding.unwrap_or(0) == 0
            && self.waiting_pipelines.unwrap_or(0) == 0
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    use super::WindReadout;
    use super::{
        AgentReadout, CameraView, ChatKind, ClockTime, ConversationReadout, ConversationRef,
        DiagnosticLine, DiagnosticsReadout, EnvironmentReadout, InventoryEntry,
        InventoryFolderReadout, LogEntry, LogLevel, LogPage, LogStream, MapItemLayerReadout,
        MapItemReadout, MapRegionReadout, NotificationReadout, OfferedButton, QuiescenceReadout,
        RegionReadout, SelectedObject, SkyReadout, SpeakerKind, StatusReadout, TeleportReadout,
        TeleportState, TranscriptLine, WaterReadout, WorldMapReadout,
    };
    use super::{AnimatedReadout, AnimationsReadout, PlayingAnimationReadout};
    use super::{DrawnMaterial, MaterialFaceReadout, MaterialLoad, MaterialsReadout, PbrFactors};
    use super::{FeetReadout, FootReadout};
    use super::{LocalLayerReadout, LocalTrackReadout, Uuid};
    use super::{MirrorReadout, MirrorsReadout, ParcelMediaReadout};
    use super::{ParticleCloudReadout, ParticlesReadout};

    /// Serializes `value`, reads it back and checks nothing was lost.
    fn round_trip<T>(value: &T) -> Result<String, serde_json::Error>
    where
        T: Serialize + DeserializeOwned + PartialEq + core::fmt::Debug,
    {
        let json = serde_json::to_string(value)?;
        let back: T = serde_json::from_str(&json)?;
        assert_eq!(&back, value, "{json}");
        Ok(json)
    }

    #[test]
    fn conversations_round_trip() -> Result<(), serde_json::Error> {
        let nearby = ConversationReadout {
            conversation: ConversationRef::Nearby,
            unread: 2,
            lines: vec![
                TranscriptLine {
                    own: false,
                    speaker: "Door".to_owned(),
                    speaker_id: Some(uuid::Uuid::from_u128(7)),
                    speaker_kind: SpeakerKind::Object,
                    chat_kind: Some(ChatKind::Other(42)),
                    text: "Locked".to_owned(),
                },
                TranscriptLine {
                    own: false,
                    speaker: "Second Life".to_owned(),
                    speaker_id: None,
                    speaker_kind: SpeakerKind::System,
                    chat_kind: Some(ChatKind::Region),
                    text: "Restart".to_owned(),
                },
            ],
        };
        round_trip(&nearby)?;
        for conversation in [
            ConversationRef::Direct(uuid::Uuid::from_u128(1)),
            ConversationRef::Group(uuid::Uuid::from_u128(2)),
            ConversationRef::Conference(uuid::Uuid::from_u128(3)),
        ] {
            round_trip(&ConversationReadout {
                conversation,
                unread: 0,
                lines: vec![TranscriptLine {
                    own: true,
                    speaker: "You".to_owned(),
                    speaker_id: None,
                    speaker_kind: SpeakerKind::Agent,
                    chat_kind: None,
                    text: "hi".to_owned(),
                }],
            })?;
        }
        assert_eq!(
            serde_json::to_string(&ConversationRef::Nearby)?,
            r#"{"kind":"nearby"}"#
        );
        Ok(())
    }

    #[test]
    fn notifications_and_status_round_trip() -> Result<(), serde_json::Error> {
        round_trip(&NotificationReadout {
            id: 3,
            template: "TeleportOffered".to_owned(),
            text: "Come here".to_owned(),
            buttons: vec![OfferedButton {
                name: "Teleport".to_owned(),
                label: "Teleport".to_owned(),
                default: true,
            }],
            live: false,
            response: Some("Teleport".to_owned()),
        })?;
        round_trip(&StatusReadout {
            region: Some("East".to_owned()),
            parcel: None,
            balance: Some(-5),
            time: ClockTime {
                hour: 23,
                minute: 59,
            },
        })?;
        Ok(())
    }

    #[test]
    fn agent_round_trips_in_every_teleport_state() -> Result<(), serde_json::Error> {
        for state in [
            TeleportState::Idle,
            TeleportState::Requested,
            TeleportState::InProgress,
            TeleportState::Arriving,
            TeleportState::Succeeded,
            TeleportState::Failed {
                reason: "no".to_owned(),
                detail: Some("blocked".to_owned()),
            },
        ] {
            round_trip(&AgentReadout {
                agent_id: Some(uuid::Uuid::from_u128(1)),
                region: Some(RegionReadout {
                    name: Some("Default Region".to_owned()),
                    handle: (256_000_u64 << 32) | 256_000,
                    id: None,
                }),
                position: Some([128.0, 128.0, 25.5]),
                seated_on: None,
                teleport: Some(TeleportReadout {
                    state,
                    destination: None,
                    message: Some("Requesting".to_owned()),
                    stalled: true,
                }),
                camera: Some(CameraView::Mouselook),
                heading: Some(1.5),
                camera_eye: Some([120.0, 128.0, 27.0]),
                ground_height: Some(24.0),
                foot_plane: Some([0.0, 0.0, 1.0, 24.0]),
                feet: Some(FeetReadout {
                    left: FootReadout {
                        ankle: [128.1, 128.0, 24.1],
                        ground: Some(24.0),
                    },
                    right: FootReadout {
                        ankle: [127.9, 128.0, 24.1],
                        ground: None,
                    },
                    foot_ik_weight: 1.0,
                    standing: true,
                }),
                published_bakes: vec![uuid::Uuid::from_u128(0xBA4E)],
            })?;
        }
        let json = serde_json::to_string(&TeleportReadout {
            state: TeleportState::Idle,
            destination: None,
            message: None,
            stalled: false,
        })?;
        assert_eq!(json, r#"{"state":"idle"}"#);
        for view in [
            CameraView::ThirdPerson,
            CameraView::Mouselook,
            CameraView::Flycam,
        ] {
            round_trip(&view)?;
        }
        Ok(())
    }

    #[test]
    fn environment_round_trips() -> Result<(), serde_json::Error> {
        let json = round_trip(&EnvironmentReadout {
            sky: Some(SkyReadout {
                name: "Midday".to_owned(),
                ambient: [1.0, 0.0, 0.0],
                haze_density: 0.5,
                sun: [0.0, 1.5],
            }),
            local_sky: true,
            transition: Some(0.25),
            water: Some(WaterReadout {
                name: "Default".to_owned(),
                fog_density: 4.0,
            }),
            previewing: vec!["settings-editor-sky".to_owned()],
            local: LocalLayerReadout {
                day: Some(LocalTrackReadout {
                    name: "Sunrise".to_owned(),
                    asset: Some(Uuid::from_u128(1)),
                }),
                sky: None,
                water: Some(LocalTrackReadout {
                    name: "Edited".to_owned(),
                    asset: None,
                }),
            },
            clouds_paused: true,
        })?;
        assert_eq!(
            json,
            r#"{"sky":{"name":"Midday","ambient":[1.0,0.0,0.0],"haze_density":0.5,"sun":[0.0,1.5]},"local_sky":true,"transition":0.25,"water":{"name":"Default","fog_density":4.0},"previewing":["settings-editor-sky"],"local":{"day":{"name":"Sunrise","asset":"00000000-0000-0000-0000-000000000001"},"water":{"name":"Edited"}},"clouds_paused":true}"#
        );
        let none = round_trip(&EnvironmentReadout {
            sky: None,
            local_sky: false,
            transition: None,
            water: None,
            previewing: Vec::new(),
            local: LocalLayerReadout::default(),
            clouds_paused: false,
        })?;
        assert_eq!(none, r#"{"local_sky":false}"#);
        Ok(())
    }

    #[test]
    fn world_map_round_trips() -> Result<(), serde_json::Error> {
        let json = round_trip(&WorldMapReadout {
            regions: vec![MapRegionReadout {
                name: "Home".to_owned(),
                grid: [1000, 1000],
            }],
            items: vec![MapItemLayerReadout {
                grid: [1000, 1000],
                kind: 6,
                items: vec![MapItemReadout {
                    at: [1.0, 1.0],
                    extra: 0,
                    extra2: 0,
                    drawn: false,
                }],
            }],
            tile_server: Some("http://127.0.0.1:9000/".to_owned()),
            tiles_ready: 4,
            tiles_pending: 1,
            tiles_absent: 2,
        })?;
        assert_eq!(
            json,
            r#"{"regions":[{"name":"Home","grid":[1000,1000]}],"items":[{"grid":[1000,1000],"kind":6,"items":[{"at":[1.0,1.0],"extra":0,"extra2":0,"drawn":false}]}],"tile_server":"http://127.0.0.1:9000/","tiles_ready":4,"tiles_pending":1,"tiles_absent":2}"#
        );
        let nothing = round_trip(&WorldMapReadout::default())?;
        assert_eq!(
            nothing,
            r#"{"tiles_ready":0,"tiles_pending":0,"tiles_absent":0}"#
        );
        Ok(())
    }

    #[test]
    fn parcel_media_round_trips() -> Result<(), serde_json::Error> {
        let json = round_trip(&ParcelMediaReadout {
            url: Some("https://video.example/feature.mp4".to_owned()),
            media_type: "video/mp4".to_owned(),
            texture: Some(uuid::Uuid::from_u128(0x5C2E)),
            engine: Some("video".to_owned()),
            faces: 3,
        })?;
        assert_eq!(
            json,
            r#"{"url":"https://video.example/feature.mp4","media_type":"video/mp4","texture":"00000000-0000-0000-0000-000000005c2e","engine":"video","faces":3}"#
        );
        let nothing = round_trip(&ParcelMediaReadout::default())?;
        assert_eq!(nothing, r#"{"faces":0}"#);
        Ok(())
    }

    #[test]
    fn mirrors_round_trip() -> Result<(), serde_json::Error> {
        let json = round_trip(&MirrorsReadout {
            enabled: true,
            mirrors: vec![MirrorReadout {
                full_id: uuid::Uuid::from_u128(0x3d),
                captures: 12,
            }],
        })?;
        assert_eq!(
            json,
            r#"{"enabled":true,"mirrors":[{"full_id":"00000000-0000-0000-0000-00000000003d","captures":12}]}"#
        );
        let nothing = round_trip(&MirrorsReadout::default())?;
        assert_eq!(nothing, r#"{"enabled":false}"#);
        Ok(())
    }

    #[test]
    fn particles_round_trip() -> Result<(), serde_json::Error> {
        let json = round_trip(&ParticlesReadout {
            clouds: vec![ParticleCloudReadout {
                full_id: uuid::Uuid::from_u128(0x9a),
                cloud: 77,
                live: 25,
                shown: true,
                shown_frames: 300,
                emptied: 0,
                restarts: 0,
            }],
        })?;
        assert_eq!(
            json,
            r#"{"clouds":[{"full_id":"00000000-0000-0000-0000-00000000009a","cloud":77,"live":25,"shown":true,"shown_frames":300,"emptied":0,"restarts":0}]}"#
        );
        let nothing = round_trip(&ParticlesReadout::default())?;
        assert_eq!(nothing, "{}");
        Ok(())
    }

    #[test]
    fn materials_round_trip() -> Result<(), serde_json::Error> {
        let factors = PbrFactors {
            base_color: [1.0, 0.5, 0.25, 1.0],
            metallic: 1.0,
            roughness: 0.0,
        };
        let json = round_trip(&MaterialsReadout {
            faces: vec![
                MaterialFaceReadout {
                    full_id: uuid::Uuid::from_u128(0x9a),
                    face: 2,
                    material: uuid::Uuid::from_u128(0x3a),
                    load: MaterialLoad::Loaded,
                    overridden: false,
                    hidden: false,
                    decoded: Some(factors),
                    drawn: Some(DrawnMaterial { pbr: true, factors }),
                },
                MaterialFaceReadout {
                    full_id: uuid::Uuid::from_u128(0x9a),
                    face: 3,
                    material: uuid::Uuid::from_u128(0x3b),
                    load: MaterialLoad::Loading,
                    overridden: true,
                    hidden: false,
                    decoded: None,
                    drawn: None,
                },
            ],
        })?;
        assert_eq!(
            json,
            r#"{"faces":[{"full_id":"00000000-0000-0000-0000-00000000009a","face":2,"material":"00000000-0000-0000-0000-00000000003a","load":"loaded","overridden":false,"hidden":false,"decoded":{"base_color":[1.0,0.5,0.25,1.0],"metallic":1.0,"roughness":0.0},"drawn":{"pbr":true,"factors":{"base_color":[1.0,0.5,0.25,1.0],"metallic":1.0,"roughness":0.0}}},{"full_id":"00000000-0000-0000-0000-00000000009a","face":3,"material":"00000000-0000-0000-0000-00000000003b","load":"loading","overridden":true,"hidden":false}]}"#
        );
        let nothing = round_trip(&MaterialsReadout::default())?;
        assert_eq!(nothing, "{}");
        Ok(())
    }

    #[test]
    fn wind_round_trip() -> Result<(), serde_json::Error> {
        let json = round_trip(&WindReadout {
            heard: true,
            fade: 0.5,
            region_wind: Some([2.0, -1.0]),
            apparent: [-10.0, 0.5, 0.0],
            gain: 0.25,
            frequency: 120.0,
            pan_right: 0.5,
            playing: false,
        })?;
        assert_eq!(
            json,
            r#"{"heard":true,"fade":0.5,"region_wind":[2.0,-1.0],"apparent":[-10.0,0.5,0.0],"gain":0.25,"frequency":120.0,"pan_right":0.5,"playing":false}"#
        );
        let still = round_trip(&WindReadout::default())?;
        assert_eq!(
            still,
            r#"{"heard":false,"fade":0.0,"apparent":[0.0,0.0,0.0],"gain":0.0,"frequency":0.0,"pan_right":0.0,"playing":false}"#
        );
        Ok(())
    }

    #[test]
    fn animations_round_trip() -> Result<(), serde_json::Error> {
        let json = round_trip(&AnimationsReadout {
            avatars: vec![AnimatedReadout {
                id: Uuid::from_u128(0xA1),
                animations: vec![
                    PlayingAnimationReadout {
                        id: Uuid::from_u128(0xDA),
                        sequence: 3,
                        time: 1.5,
                        duration: Some(4.0),
                        looping: Some(true),
                        stopping: false,
                    },
                    PlayingAnimationReadout {
                        id: Uuid::from_u128(0xF0),
                        sequence: 4,
                        time: 0.25,
                        duration: None,
                        looping: None,
                        stopping: true,
                    },
                ],
            }],
            animesh: Vec::new(),
        })?;
        assert_eq!(
            json,
            r#"{"avatars":[{"id":"00000000-0000-0000-0000-0000000000a1","animations":[{"id":"00000000-0000-0000-0000-0000000000da","sequence":3,"time":1.5,"duration":4.0,"looping":true,"stopping":false},{"id":"00000000-0000-0000-0000-0000000000f0","sequence":4,"time":0.25,"stopping":true}]}],"animesh":[]}"#
        );
        Ok(())
    }

    #[test]
    fn selection_and_inventory_round_trip() -> Result<(), serde_json::Error> {
        round_trip(&vec![SelectedObject {
            full_id: uuid::Uuid::from_u128(9),
            local_id: 4,
            primary: true,
        }])?;
        round_trip(&InventoryFolderReadout {
            id: uuid::Uuid::from_u128(1),
            name: "Objects".to_owned(),
            loaded: true,
            folders: Vec::new(),
            items: vec![InventoryEntry {
                id: uuid::Uuid::from_u128(2),
                name: "Box".to_owned(),
                kind: "object".to_owned(),
            }],
        })?;
        Ok(())
    }

    #[test]
    fn logs_round_trip_and_omit_a_zero_drop() -> Result<(), serde_json::Error> {
        let page = LogPage {
            entries: vec![LogEntry {
                seq: 4,
                stream: LogStream::UiAction,
                kind: "toolbar.inventory".to_owned(),
                detail: "UiAction".to_owned(),
            }],
            next: 5,
            dropped: 0,
        };
        let json = round_trip(&page)?;
        assert!(!json.contains("dropped"), "{json}");
        round_trip(&DiagnosticsReadout {
            warnings: 3,
            errors: 1,
            lines: LogPage {
                entries: vec![DiagnosticLine {
                    seq: 0,
                    level: LogLevel::Error,
                    target: "sl_client_bevy".to_owned(),
                    message: "boom code=3".to_owned(),
                }],
                next: 1,
                dropped: 2,
            },
        })?;
        for stream in [
            LogStream::Event,
            LogStream::Command,
            LogStream::UiAction,
            LogStream::Sound,
        ] {
            let json = round_trip(&stream)?;
            assert_eq!(json, format!("\"{stream}\""), "display matches serde");
        }
        Ok(())
    }

    #[test]
    fn quiet_needs_the_region_and_nothing_outstanding() {
        let mut readout = QuiescenceReadout::default();
        assert!(!readout.is_quiet(), "no region is not quiet");
        readout.region_up = true;
        assert!(
            !readout.is_quiet(),
            "a region whose objects, the own avatar included, have not begun to arrive"
        );
        readout.agent_present = true;
        assert!(readout.is_quiet(), "a viewer with nothing to wait for");
        readout.outstanding = Some(1);
        assert!(!readout.is_quiet());
        readout.outstanding = Some(0);
        readout.waiting_pipelines = Some(2);
        assert!(!readout.is_quiet());
        readout.waiting_pipelines = Some(0);
        assert!(readout.is_quiet());
    }

    /// The breakdown travels with the total, and an empty one is left out of
    /// the JSON.
    #[test]
    fn the_outstanding_breakdown_round_trips() -> Result<(), serde_json::Error> {
        let quiet = QuiescenceReadout {
            region_up: true,
            agent_present: true,
            ..QuiescenceReadout::default()
        };
        assert_eq!(
            serde_json::to_string(&quiet)?,
            r#"{"region_up":true,"agent_present":true}"#
        );
        let busy = QuiescenceReadout {
            region_up: true,
            agent_present: true,
            outstanding: Some(3),
            outstanding_by: [("textures.downloading".to_owned(), 3)].into(),
            waiting_pipelines: Some(0),
        };
        let json = serde_json::to_string(&busy)?;
        assert!(
            json.contains(r#""outstanding_by":{"textures.downloading":3}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<QuiescenceReadout>(&json)?, busy);
        Ok(())
    }
}
