//! Scripts and notifications: dialogs, permissions, alerts, mutes.

use sl_types::chat::ChatChannel;
use sl_types::key::{ExperienceKey, InventoryKey, ObjectKey, OwnerKey, TextureKey};
use sl_types::map::{RegionCoordinates, RegionName};
use sl_wire::ControlFlags;
use sl_wire::Direction;
use uuid::Uuid;

/// A scripted-object dialog (`llDialog`/`llTextBox`), parsed from a
/// `ScriptDialog`. Reply with
/// [`Session::reply_script_dialog`](crate::Session::reply_script_dialog), passing
/// the chosen button's index/label on [`chat_channel`](ScriptDialog::chat_channel).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptDialog {
    /// The object id that raised the dialog (the reply target).
    pub object_id: ObjectKey,
    /// The object's name.
    pub object_name: String,
    /// The object owner's first name.
    pub owner_first_name: String,
    /// The object owner's last name.
    pub owner_last_name: String,
    /// The object owner's agent id (`None` if the sim did not include it).
    pub owner_id: Option<Uuid>,
    /// The dialog message text.
    pub message: String,
    /// The hidden chat channel the button reply is sent on.
    pub chat_channel: ChatChannel,
    /// The dialog's icon (texture id).
    pub image_id: TextureKey,
    /// The button labels, in order (the reply carries the chosen index/label).
    pub buttons: Vec<String>,
}

impl ScriptDialog {
    /// The magic single-button label an `llTextBox` uses instead of real
    /// buttons. When [`buttons`](Self::buttons) is exactly this, the object is
    /// requesting free-text input rather than a button choice.
    pub const TEXT_BOX_BUTTON: &'static str = "!!llTextBox!!";

    /// The most bytes a reply's label (a button, or a text box's text) can
    /// carry: `ScriptDialogReply`'s `ButtonLabel` is a one-byte-length
    /// field, and the text goes out NUL-terminated.
    pub const MAX_REPLY_BYTES: usize = 254;

    /// `reply` cut to [`MAX_REPLY_BYTES`](Self::MAX_REPLY_BYTES) at a
    /// character boundary: what a `ScriptDialogReply` can carry of it. The
    /// reference viewer does the same, cutting the bytes in its message
    /// system (`LLMessageSystem::addString`), so a longer text box reply
    /// reaches the script shortened rather than not at all.
    #[must_use]
    pub fn fit_reply(reply: &str) -> &str {
        let mut end = reply.len().min(Self::MAX_REPLY_BYTES);
        while !reply.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        reply.get(..end).unwrap_or_default()
    }

    /// Whether this dialog is an `llTextBox` free-text prompt (a single
    /// [`TEXT_BOX_BUTTON`](Self::TEXT_BOX_BUTTON) button).
    #[must_use]
    pub fn is_text_box(&self) -> bool {
        self.buttons.len() == 1
            && self
                .buttons
                .first()
                .is_some_and(|button| button == Self::TEXT_BOX_BUTTON)
    }
}

// `ScriptPermissions` (the LSL `PERMISSION_*` request/grant bitfield) now lives
// in `sl_types::lsl`; re-exported here so the existing `sl_proto::…` path is
// unchanged.
pub use sl_types::lsl::ScriptPermissions;

/// The client's responsibility for a single granted [`ScriptPermissions`] flag.
///
/// The simulator stays authoritative for *every* permission — it enforces the
/// grant end-to-end and the client's record is only a mirror, never a security
/// boundary. This classifier exists for a driver's benefit (deciding what to
/// surface and whether to cooperate), not to branch `Session` behaviour: the
/// session takes **no** autonomous action on any granted flag.
///
/// There are only two roles — there is no autonomous-action role. `TELEPORT` is
/// [`RecordOnly`](Self::RecordOnly), not an action: a granted `llTeleportAgent`
/// teleports the agent server-side and arrives as an ordinary teleport handled
/// by the teleport state machine, so the client merely mirrors the grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PermissionRole {
    /// The simulator enforces the permission end-to-end; the client only
    /// mirrors the grant and takes no action (any effect arrives later on the
    /// ordinary message path). Covers `DEBIT`, `TRIGGER_ANIMATION`, `ATTACH`,
    /// `CHANGE_LINKS`, `TELEPORT`, `EXPERIENCE`, `SILENT_ESTATE_MANAGEMENT`,
    /// `OVERRIDE_ANIMATIONS`, and `RETURN_OBJECTS`.
    RecordOnly,
    /// The grant is inert until the runtime cooperates: routing the avatar's
    /// control inputs (`TAKE_CONTROLS`, surfaced via
    /// [`Event::ScriptControlChange`](crate::Event::ScriptControlChange)) or
    /// applying camera parameters (`TRACK_CAMERA` / `CONTROL_CAMERA`, surfaced
    /// via the follow-cam events). `sl-proto` surfaces the grant and tracks the
    /// live state, but initiates nothing.
    Cooperation,
}

impl PermissionRole {
    /// Classifies a single [`ScriptPermissions`] flag bit (one of the
    /// `ScriptPermissions::*` constants) by the client's responsibility for it.
    ///
    /// Returns `None` for a value that is not exactly one recognised flag bit
    /// (zero, an unknown bit, or several bits OR-ed together) — call it per set
    /// bit of a granted bitfield, not on the whole field.
    #[must_use]
    pub const fn for_flag(flag: i32) -> Option<Self> {
        match flag {
            ScriptPermissions::TAKE_CONTROLS
            | ScriptPermissions::TRACK_CAMERA
            | ScriptPermissions::CONTROL_CAMERA => Some(Self::Cooperation),
            ScriptPermissions::DEBIT
            | ScriptPermissions::TRIGGER_ANIMATION
            | ScriptPermissions::ATTACH
            | ScriptPermissions::CHANGE_LINKS
            | ScriptPermissions::TELEPORT
            | ScriptPermissions::EXPERIENCE
            | ScriptPermissions::SILENT_ESTATE_MANAGEMENT
            | ScriptPermissions::OVERRIDE_ANIMATIONS
            | ScriptPermissions::RETURN_OBJECTS => Some(Self::RecordOnly),
            _ => None,
        }
    }
}

/// A scripted-object permission request (`llRequestPermissions`), parsed from a
/// `ScriptQuestion`. Grant (a subset) with
/// [`Session::answer_script_permissions`](crate::Session::answer_script_permissions).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptPermissionRequest {
    /// The task (object) id holding the script.
    pub task_id: ObjectKey,
    /// The script item id within the object.
    pub item_id: InventoryKey,
    /// The object's name.
    pub object_name: String,
    /// The object owner's name.
    pub object_owner: String,
    /// The experience requesting, or `None` if the request is not made under an
    /// experience.
    pub experience_id: Option<ExperienceKey>,
    /// The permissions requested.
    pub permissions: ScriptPermissions,
}

/// A public, read-only view of one recorded script-permission grant, yielded by
/// [`Session::script_grants`](crate::Session::script_grants).
///
/// The grant registry's internal types stay private; this flattens what a driver
/// needs. The simulator stays authoritative — this only mirrors what the agent
/// granted, never a security boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptGrantInfo {
    /// The task (object) id holding the script.
    pub task_id: ObjectKey,
    /// The script item id within the object.
    pub item_id: InventoryKey,
    /// The granted permission subset. Empty when `denied` is set (an explicit
    /// deny grants nothing).
    pub granted: ScriptPermissions,
    /// `true` when the agent explicitly *denied* this script (answered with no
    /// permissions); `granted` is then empty. Distinct from a never-asked
    /// holder, which yields no [`ScriptGrantInfo`] at all.
    pub denied: bool,
    /// Whether the holder is one of this agent's attachments (the grant crosses
    /// regions with the avatar) rather than an in-world object.
    pub is_attachment: bool,
    /// The experience the grant was made under, or `None` outside an experience.
    pub experience_id: Option<ExperienceKey>,
}

/// The tri-state status of a script's permission request in the session's
/// permission mirror, returned by
/// [`Session::script_permission_status`](crate::Session::script_permission_status).
///
/// Distinguishes a script the agent has never been asked about from one it
/// explicitly denied — a distinction the driver's prompt UI needs (it may want
/// to surface "you previously refused this script"). The simulator stays
/// authoritative; this mirrors the agent's recorded answer, never a security
/// boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScriptPermissionStatus {
    /// No answer from this script's permission request has been recorded (the
    /// holder is absent from the mirror).
    NeverAsked,
    /// The agent explicitly denied this script (answered with no permissions).
    Denied,
    /// The agent granted this (non-empty) permission subset.
    Granted(ScriptPermissions),
}

/// A scripted-object request to open a URL (`llLoadURL`), parsed from a
/// `LoadURL`. There is no reply; the client decides whether to open the URL.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoadUrlRequest {
    /// The object's name.
    pub object_name: String,
    /// The object id.
    pub object_id: ObjectKey,
    /// The object's owner — an agent or a group.
    pub owner: OwnerKey,
    /// The accompanying message text.
    pub message: String,
    /// The URL the object asks to open.
    pub url: url::Url,
}

/// What a [`ScriptTeleportRequest`] asks the viewer to do with its world map:
/// the `BEACON_SHOW_MAP` and `BEACON_FOCUS_MAP` bits of the reference viewer's
/// `indra_constants.h`, which are `llMapBeacon`'s two options too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptTeleportFlags(pub u32);

impl ScriptTeleportFlags {
    /// Open the world map at the destination.
    pub const SHOW_MAP: u32 = 1;
    /// Give the opened map the keyboard focus.
    pub const FOCUS_MAP: u32 = 2;

    /// What a request without an options block means: open the map and focus it
    /// (`process_script_teleport_request`).
    pub const UNSTATED: Self = Self(Self::SHOW_MAP | Self::FOCUS_MAP);

    /// Whether all of the bits in `mask` are set.
    #[must_use]
    pub const fn contains(self, mask: u32) -> bool {
        self.0 & mask == mask
    }
}

/// A scripted object's request to point the agent at a place
/// (`llMapDestination`, `llMapBeacon`; `ScriptTeleportRequest`). Despite the
/// message's name nobody is teleported: a viewer tracks the place, and opens
/// its world map there if [`asked`](Self::asked) says so. There is no reply.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScriptTeleportRequest {
    /// The requesting object's name.
    pub object_name: String,
    /// The destination region (simulator) name, or `None` when the request
    /// carried an empty (unknown) name.
    pub region_name: Option<RegionName>,
    /// The destination position within the region, in metres.
    pub position: RegionCoordinates,
    /// The look-at direction on arrival.
    pub look_at: Direction,
    /// The flags of the request's first options block (`Options.Flags`), or
    /// `None` if it has none, which is not the same as no flag set: see
    /// [`asked`](Self::asked).
    pub flags: Option<ScriptTeleportFlags>,
}

impl ScriptTeleportRequest {
    /// What is asked of the world map, with the default where the request does
    /// not say.
    #[must_use]
    pub fn asked(&self) -> ScriptTeleportFlags {
        self.flags.unwrap_or(ScriptTeleportFlags::UNSTATED)
    }
}

/// A structured, localizable alert (`AlertInfo`): a message *key* the client
/// looks up in its `alerts.xml` (or equivalent) to produce a localized string,
/// together with the substitution parameters for that template. Carried by
/// messages such as `TeleportFailed` and `AlertMessage` alongside a plain
/// fallback string. Mirrors the viewer's `AlertInfo` block.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AlertInfo {
    /// The localizable message key (`Message`), e.g. `RegionEntryAccessBlocked`.
    /// Empty if the simulator sent no key.
    pub message: String,
    /// The substitution parameters for the keyed template (`ExtraParams`), as the
    /// raw string the simulator sent: a serialized LLSD map (Second Life sends
    /// `<? LLSD/XML ?>` XML), read by [`AlertInfo::parameters`]. Empty when the
    /// alert takes no parameters.
    pub extra_params: String,
}

impl AlertInfo {
    /// The template's substitution parameters, by name, in name order: the
    /// [`extra_params`](Self::extra_params) map read in whichever LLSD encoding
    /// it came in, as the reference's `LLSDSerialize::deserialize` reads it,
    /// each value as the text the reference substitutes (`asString`).
    ///
    /// Empty when there are none, or when the blob is not a serialized map —
    /// the reference shows such an alert without its parameters too.
    #[must_use]
    pub fn parameters(&self) -> Vec<(String, String)> {
        if self.extra_params.trim().is_empty() {
            return Vec::new();
        }
        let Ok(sl_wire::Llsd::Map(map)) =
            sl_wire::parse_llsd_serialized(self.extra_params.as_bytes())
        else {
            return Vec::new();
        };
        let mut parameters: Vec<(String, String)> = map
            .into_iter()
            .map(|(key, value)| (key, llsd_as_string(&value)))
            .collect();
        parameters.sort();
        parameters
    }
}

/// An LLSD value as the reference's `LLSD::asString` writes it.
fn llsd_as_string(value: &sl_wire::Llsd) -> String {
    match value {
        sl_wire::Llsd::Undef | sl_wire::Llsd::Map(_) | sl_wire::Llsd::Array(_) => String::new(),
        sl_wire::Llsd::Boolean(flag) => flag.to_string(),
        sl_wire::Llsd::Integer(number) => number.to_string(),
        sl_wire::Llsd::Real(number) => number.to_string(),
        sl_wire::Llsd::String(text) | sl_wire::Llsd::Date(text) | sl_wire::Llsd::Uri(text) => {
            text.clone()
        }
        sl_wire::Llsd::Uuid(id) => id.to_string(),
        sl_wire::Llsd::Binary(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Whether a scripted object is *taking* the named movement controls or
/// *releasing* them — the `TakeControls` wire flag on a `ScriptControlChange.Data`
/// block (`llTakeControls` vs `llReleaseControls`), modelled as a named intent
/// rather than a bare `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScriptControlAction {
    /// The script is *taking* the named controls (the `TakeControls` flag is
    /// set): route the control inputs to the script.
    Take,
    /// The script is *releasing* the named controls (the `TakeControls` flag is
    /// clear): stop routing them to the script.
    Release,
}

impl ScriptControlAction {
    /// Whether this action sets the `TakeControls` wire flag: `true` for
    /// [`Take`](Self::Take), `false` for [`Release`](Self::Release).
    #[must_use]
    pub const fn takes_controls(self) -> bool {
        matches!(self, Self::Take)
    }

    /// The action for a `TakeControls` flag bit: [`Take`](Self::Take) when set,
    /// [`Release`](Self::Release) when clear.
    #[must_use]
    pub const fn from_take_controls(take_controls: bool) -> Self {
        if take_controls {
            Self::Take
        } else {
            Self::Release
        }
    }
}

/// One control-grant change requested by a scripted object (`llTakeControls` /
/// `llReleaseControls`), parsed from one `ScriptControlChange.Data` block. The
/// sim sends this after the agent granted a script
/// [`ScriptPermissions::TAKE_CONTROLS`]; the client should route the named
/// control inputs to the script (and, when [`action`](Self::action) is
/// [`ScriptControlAction::Release`], stop doing so).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptControl {
    /// Whether the script is *taking* the named controls or releasing them.
    pub action: ScriptControlAction,
    /// The movement-control bits the script is taking or releasing.
    pub controls: ControlFlags,
    /// Whether the named control inputs should still drive the agent in addition
    /// to being passed to the script (`PassToAgent`). When `false`, the script
    /// consumes them and the avatar does not move from them.
    pub pass_to_agent: bool,
}

/// A public, read-only snapshot of which movement controls scripts currently
/// hold, returned by [`Session::script_controls`](crate::Session::script_controls).
///
/// Mirrors the viewer's two taken-control sets, split by `PassToAgent`: controls
/// the script *consumes* (the avatar does not move from the input) versus
/// controls *also* passed to the agent. The session tracks this from the inbound
/// `ScriptControlChange` and clears it on
/// [`Session::release_script_controls`](crate::Session::release_script_controls).
/// The per-control take counts stay private; this exposes only the union of
/// currently-held bits. The simulator stays authoritative — this is an
/// API-convenience mirror, never a security boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptControlsInfo {
    /// Controls scripts hold and *consume* (`PassToAgent` was clear; the avatar
    /// does not move from these inputs). The union of every consumed control bit
    /// a script currently holds.
    pub taken: ControlFlags,
    /// Controls scripts hold that are *also* passed to the agent (`PassToAgent`
    /// was set; the input both drives the avatar and reaches the script). The
    /// union of every passed-on control bit a script currently holds.
    pub passed_to_agent: ControlFlags,
}

/// A complete, read-only snapshot of the session's script-permission mirror,
/// returned by
/// [`Session::script_permission_state`](crate::Session::script_permission_state)
/// and delivered to a driver as
/// [`Event::ScriptPermissionState`](crate::Event::ScriptPermissionState) in
/// reply to a [`Command::QueryScriptPermissions`](crate::Command::QueryScriptPermissions).
///
/// Bundles the two permission stores: every recorded grant/denial
/// ([`ScriptGrantInfo`], including explicit denials) and the currently-held
/// movement controls ([`ScriptControlsInfo`]). The simulator stays
/// authoritative — this is an API-convenience mirror of what the agent answered,
/// never a security boundary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptPermissionState {
    /// Every recorded grant or denial, in deterministic order (a never-asked
    /// script is absent).
    pub grants: Vec<ScriptGrantInfo>,
    /// Which movement controls scripts currently hold, split by `PassToAgent`.
    pub controls: ScriptControlsInfo,
}

/// One follow-camera parameter a scripted object sets via `llSetCameraParams`,
/// the `Type` field of a `SetFollowCamProperties.CameraProperty` block. The
/// numeric values match the viewer's `EFollowCamAttributes`
/// (`llfollowcamparams.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum FollowCamProperty {
    /// `FOLLOWCAM_PITCH` — camera pitch angle (degrees).
    Pitch,
    /// `FOLLOWCAM_FOCUS_OFFSET` — focus offset (sent as the X/Y/Z trio below).
    FocusOffset,
    /// `FOLLOWCAM_FOCUS_OFFSET_X` — focus offset X component.
    FocusOffsetX,
    /// `FOLLOWCAM_FOCUS_OFFSET_Y` — focus offset Y component.
    FocusOffsetY,
    /// `FOLLOWCAM_FOCUS_OFFSET_Z` — focus offset Z component.
    FocusOffsetZ,
    /// `FOLLOWCAM_POSITION_LAG` — camera position lag (seconds).
    PositionLag,
    /// `FOLLOWCAM_FOCUS_LAG` — camera focus lag (seconds).
    FocusLag,
    /// `FOLLOWCAM_DISTANCE` — camera distance from the focus (metres).
    Distance,
    /// `FOLLOWCAM_BEHINDNESS_ANGLE` — behindness angle (degrees).
    BehindnessAngle,
    /// `FOLLOWCAM_BEHINDNESS_LAG` — behindness lag (seconds).
    BehindnessLag,
    /// `FOLLOWCAM_POSITION_THRESHOLD` — position movement threshold (metres).
    PositionThreshold,
    /// `FOLLOWCAM_FOCUS_THRESHOLD` — focus movement threshold (metres).
    FocusThreshold,
    /// `FOLLOWCAM_ACTIVE` — whether the follow-camera is active (non-zero = on).
    Active,
    /// `FOLLOWCAM_POSITION` — camera position (sent as the X/Y/Z trio below).
    Position,
    /// `FOLLOWCAM_POSITION_X` — camera position X component.
    PositionX,
    /// `FOLLOWCAM_POSITION_Y` — camera position Y component.
    PositionY,
    /// `FOLLOWCAM_POSITION_Z` — camera position Z component.
    PositionZ,
    /// `FOLLOWCAM_FOCUS` — camera focus point (sent as the X/Y/Z trio below).
    Focus,
    /// `FOLLOWCAM_FOCUS_X` — camera focus X component.
    FocusX,
    /// `FOLLOWCAM_FOCUS_Y` — camera focus Y component.
    FocusY,
    /// `FOLLOWCAM_FOCUS_Z` — camera focus Z component.
    FocusZ,
    /// `FOLLOWCAM_POSITION_LOCKED` — whether the position is locked (non-zero).
    PositionLocked,
    /// `FOLLOWCAM_FOCUS_LOCKED` — whether the focus is locked (non-zero).
    FocusLocked,
    /// An unrecognised property type, preserved verbatim.
    Unknown(i32),
}

impl FollowCamProperty {
    /// Classifies a `CameraProperty.Type` wire value.
    #[must_use]
    pub const fn from_i32(value: i32) -> Self {
        match value {
            0 => Self::Pitch,
            1 => Self::FocusOffset,
            2 => Self::FocusOffsetX,
            3 => Self::FocusOffsetY,
            4 => Self::FocusOffsetZ,
            5 => Self::PositionLag,
            6 => Self::FocusLag,
            7 => Self::Distance,
            8 => Self::BehindnessAngle,
            9 => Self::BehindnessLag,
            10 => Self::PositionThreshold,
            11 => Self::FocusThreshold,
            12 => Self::Active,
            13 => Self::Position,
            14 => Self::PositionX,
            15 => Self::PositionY,
            16 => Self::PositionZ,
            17 => Self::Focus,
            18 => Self::FocusX,
            19 => Self::FocusY,
            20 => Self::FocusZ,
            21 => Self::PositionLocked,
            22 => Self::FocusLocked,
            other => Self::Unknown(other),
        }
    }

    /// The wire value for this property type.
    #[must_use]
    pub const fn to_i32(self) -> i32 {
        match self {
            Self::Pitch => 0,
            Self::FocusOffset => 1,
            Self::FocusOffsetX => 2,
            Self::FocusOffsetY => 3,
            Self::FocusOffsetZ => 4,
            Self::PositionLag => 5,
            Self::FocusLag => 6,
            Self::Distance => 7,
            Self::BehindnessAngle => 8,
            Self::BehindnessLag => 9,
            Self::PositionThreshold => 10,
            Self::FocusThreshold => 11,
            Self::Active => 12,
            Self::Position => 13,
            Self::PositionX => 14,
            Self::PositionY => 15,
            Self::PositionZ => 16,
            Self::Focus => 17,
            Self::FocusX => 18,
            Self::FocusY => 19,
            Self::FocusZ => 20,
            Self::PositionLocked => 21,
            Self::FocusLocked => 22,
            Self::Unknown(other) => other,
        }
    }
}

/// One follow-camera parameter and its value, from a
/// `SetFollowCamProperties.CameraProperty` block (`llSetCameraParams`).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FollowCamPropertyValue {
    /// Which camera parameter this sets.
    pub property: FollowCamProperty,
    /// The parameter's value (interpretation depends on
    /// [`property`](Self::property) — angle, distance, lag, boolean flag, …).
    pub value: f32,
}

/// The kind of thing a mute-list entry blocks, from the `MuteType` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum MuteType {
    /// A mute by display name only (no specific id).
    ByName,
    /// A muted agent (avatar).
    Agent,
    /// A muted object.
    Object,
    /// A muted group.
    Group,
    /// A muted external (e.g. hypergrid) entity.
    External,
    /// An unrecognised mute-type value, preserved verbatim.
    Unknown(i32),
}

impl MuteType {
    /// Classifies a `MuteType` wire value.
    #[must_use]
    pub const fn from_i32(value: i32) -> Self {
        match value {
            0 => Self::ByName,
            1 => Self::Agent,
            2 => Self::Object,
            3 => Self::Group,
            4 => Self::External,
            other => Self::Unknown(other),
        }
    }

    /// The wire value for this mute type.
    #[must_use]
    pub const fn to_i32(self) -> i32 {
        match self {
            Self::ByName => 0,
            Self::Agent => 1,
            Self::Object => 2,
            Self::Group => 3,
            Self::External => 4,
            Self::Unknown(other) => other,
        }
    }
}

/// The per-entry mute flags bitfield. **Each set bit is an *exception*** — it
/// means "do *not* mute this aspect" — so `MuteFlags(0)` mutes everything (the
/// usual case). The flag values match the viewer's `LLMute::flag*` constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct MuteFlags(pub u32);

impl MuteFlags {
    /// Do not mute the target's text chat.
    pub const ALLOW_TEXT_CHAT: u32 = 0x1;
    /// Do not mute the target's voice chat.
    pub const ALLOW_VOICE_CHAT: u32 = 0x2;
    /// Do not mute the target's particles.
    pub const ALLOW_PARTICLES: u32 = 0x4;
    /// Do not mute the target's object sounds.
    pub const ALLOW_OBJECT_SOUNDS: u32 = 0x8;

    /// Whether all of the bits in `mask` are set.
    #[must_use]
    pub const fn contains(self, mask: u32) -> bool {
        self.0 & mask == mask
    }
}

/// One entry in the agent's mute (block) list, parsed from the downloaded mute
/// file ([`Event::MuteList`](crate::Event::MuteList)).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MuteEntry {
    /// The muted entity's id (nil for a [`MuteType::ByName`] mute).
    pub id: Uuid,
    /// The muted entity's name.
    pub name: String,
    /// What kind of entity is muted.
    pub mute_type: MuteType,
    /// The per-entry exception flags.
    pub flags: MuteFlags,
}

// ---------------------------------------------------------------------------
// Script upload & compilation control (`UpdateScriptAgent` / `UpdateScriptTask`).
// ---------------------------------------------------------------------------

/// The compiler / runtime backend a script upload asks the simulator to compile
/// for — the `target` field of an `UpdateScriptAgent` / `UpdateScriptTask`
/// capability POST.
///
/// The **simulator** compiles; this only *requests* a backend (the viewer never
/// compiles locally). Second Life honours the token; OpenSim ignores it and picks
/// the language from a source-header comment, so an unknown backend does no harm
/// there.
///
/// `#[non_exhaustive]`: Linden Lab's own viewer moved this from a fixed
/// `{ LSL2, MONO }` enum to a free-form combo whose values now include `luau`
/// (Lua/SLua), with more runtimes (e.g. a new LSL VM) in progress. New backends
/// arrive rarely (every few years), so each is added as a variant when it ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ScriptTarget {
    /// Legacy LSL bytecode (`"lsl2"`).
    Lsl2,
    /// Mono / CIL (`"mono"`) — the Second Life default for LSL.
    Mono,
    /// Lua / SLua, compiled with Luau (`"luau"`).
    Luau,
}

impl ScriptTarget {
    /// The wire token for this backend (the `target` field value).
    #[must_use]
    pub const fn to_wire(self) -> &'static str {
        match self {
            Self::Lsl2 => "lsl2",
            Self::Mono => "mono",
            Self::Luau => "luau",
        }
    }

    /// Classifies a `target` wire token, or `None` for one this build does not
    /// know (a backend Linden Lab has added but this crate has not yet modelled).
    #[must_use]
    pub fn from_wire(token: &str) -> Option<Self> {
        match token {
            "lsl2" => Some(Self::Lsl2),
            "mono" => Some(Self::Mono),
            "luau" => Some(Self::Luau),
            _ => None,
        }
    }
}

/// The scripting language a script inventory item is written in, carried in the
/// low byte of the item's `flags` (`II_FLAGS_SUBTYPE_MASK`), as Linden Lab's
/// viewer records it (`ScriptSubtype_t`). Distinct from [`ScriptTarget`], which
/// is a per-upload *compile* request; this is a persisted property of the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ScriptLanguage {
    /// LSL (`SST_LSL = 0`).
    Lsl,
    /// Lua / SLua (`SST_LUA = 1`).
    Luau,
}

impl ScriptLanguage {
    /// The item-`flags` low-byte mask carrying the script subtype
    /// (`II_FLAGS_SUBTYPE_MASK`).
    pub const SUBTYPE_MASK: u32 = 0x0000_00ff;

    /// The `ScriptSubtype_t` byte for this language (`SST_LSL`/`SST_LUA`).
    #[must_use]
    pub const fn subtype(self) -> u8 {
        match self {
            Self::Lsl => 0,
            Self::Luau => 1,
        }
    }

    /// Classifies a `ScriptSubtype_t` byte, or `None` for an unknown subtype.
    #[must_use]
    pub const fn from_subtype(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Lsl),
            1 => Some(Self::Luau),
            _ => None,
        }
    }

    /// The language recorded in an inventory item's `flags`, reading the subtype
    /// low byte ([`SUBTYPE_MASK`](Self::SUBTYPE_MASK)); `None` for an unknown
    /// subtype.
    #[must_use]
    pub fn from_item_flags(flags: u32) -> Option<Self> {
        let byte = u8::try_from(flags & Self::SUBTYPE_MASK).ok()?;
        Self::from_subtype(byte)
    }
}

/// Where a script's source is being uploaded to — selecting the capability and
/// the request body for [`Command::UploadScript`](crate::Command::UploadScript).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScriptUploadLocation {
    /// A script item in the agent's own inventory (`UpdateScriptAgent`).
    AgentInventory {
        /// The script inventory item whose source is being replaced.
        item_id: InventoryKey,
    },
    /// A script item inside an in-world object's task inventory
    /// (`UpdateScriptTask`).
    TaskInventory {
        /// The object (task) holding the script.
        task_id: ObjectKey,
        /// The script item within that object's inventory.
        item_id: InventoryKey,
        /// Whether the script should be running after the update
        /// (`is_script_running`).
        running: bool,
        /// The experience the script runs under, or `None` outside an experience.
        experience: Option<ExperienceKey>,
    },
}

/// One compiler diagnostic from a script upload, parsed (best-effort) out of one
/// entry of the capability response's `errors` array.
///
/// The [`raw`](Self::raw) string is always preserved verbatim; [`line`](Self::line)
/// / [`column`](Self::column) / [`message`](Self::message) are a best-effort split
/// of the grid's format (Second Life Mono and OpenSim XEngine format these
/// differently), falling back to `line`/`column` `None` and `message == raw` when
/// no position prefix is recognised.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptCompileError {
    /// The diagnostic string exactly as the simulator sent it.
    pub raw: String,
    /// The 1-based source line, if a position prefix was recognised.
    pub line: Option<u32>,
    /// The 1-based source column, if the position prefix carried one (a
    /// Luau error names its line only), counted in
    /// [`column_unit`](Self::column_unit)s;
    /// [`character_column`](Self::character_column) puts it in characters.
    pub column: Option<u32>,
    /// What [`column`](Self::column) counts: Second Life's compiler counts
    /// bytes, OpenSim's engines characters.
    pub column_unit: ColumnUnit,
    /// The human-readable message (the diagnostic with any position prefix
    /// stripped, or the whole string when none was found).
    pub message: String,
}

/// What a compiler's error column counts along its line — measured by the
/// `script-compile` census with three two-byte characters before a fault
/// (`book/src/gridspec/lsl.md` § Compiling).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ColumnUnit {
    /// Bytes of the line's UTF-8 — Second Life's Mono, LSL2 and Luau
    /// compilers.
    Bytes,
    /// Characters — OpenSim's YEngine and XEngine.
    Characters,
}

impl ScriptCompileError {
    /// Parses one compiler-error string into a structured diagnostic, keeping the
    /// original in [`raw`](Self::raw). Recognises a leading `(line, col)` prefix,
    /// a Luau `:line:` prefix or a `line:col:` prefix, else leaves the position
    /// empty and the whole string as the message.
    ///
    /// Every LSL compiler measured counts a `(line, col)` position **from zero**
    /// — Second Life's Mono and LSL2 (`(4, 20) : ERROR : Syntax error` for a
    /// fault on line 5, column 21), OpenSim's YEngine (`(4,20) Error: …`) and
    /// XEngine, which subtracts one from its own positions for the reference
    /// viewer, whose editor is zero-based — so both numbers are moved to one-based
    /// here (`book/src/gridspec/lsl.md` § Compiling). Second Life's Luau compiler
    /// names a one-based line and no column (`:2: Expected identifier …`).
    ///
    /// The format also tells the compilers' column units apart: Second Life
    /// writes the position with a space after the comma (`(4, 41)`) and counts
    /// bytes; OpenSim's engines write none (`(4,38)`) and count characters.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if let Some((line, column, column_unit, message)) = parse_paren_position(trimmed) {
            return Self {
                raw: raw.to_owned(),
                line: Some(line.saturating_add(1)),
                column: Some(column.saturating_add(1)),
                column_unit,
                message,
            };
        }
        if let Some((line, message)) = parse_luau_position(trimmed) {
            return Self {
                raw: raw.to_owned(),
                line: Some(line),
                column: None,
                column_unit: ColumnUnit::Bytes,
                message,
            };
        }
        if let Some((line, column, message)) = parse_colon_position(trimmed) {
            return Self {
                raw: raw.to_owned(),
                line: Some(line),
                column: Some(column),
                column_unit: ColumnUnit::Characters,
                message,
            };
        }
        Self {
            raw: raw.to_owned(),
            line: None,
            column: None,
            column_unit: ColumnUnit::Characters,
            message: trimmed.to_owned(),
        }
    }

    /// The one-based column in characters of [`line`](Self::line) of the
    /// `source` the error is about, converted from a byte column (Second
    /// Life's) — a column inside a character is that character's. A column of
    /// a line `source` does not have is returned as it is.
    #[must_use]
    pub fn character_column(&self, source: &str) -> Option<u32> {
        let column = self.column?;
        if self.column_unit == ColumnUnit::Characters {
            return Some(column);
        }
        let index = usize::try_from(self.line?.saturating_sub(1)).ok()?;
        let Some(text) = source.split('\n').nth(index) else {
            return Some(column);
        };
        let bytes = usize::try_from(column.saturating_sub(1)).unwrap_or(usize::MAX);
        let characters = text
            .char_indices()
            .take_while(|(offset, _character)| *offset < bytes)
            .count();
        let characters = if bytes > text.len() {
            // Past the line's end: the bytes beyond it count one each.
            characters.saturating_add(bytes.saturating_sub(text.len()))
        } else {
            characters
        };
        u32::try_from(characters).ok()?.checked_add(1)
    }

    /// Renders this grid-side compiler error against the script `source` through
    /// `sl-lsl`'s diagnostic machinery — the *same* renderer a locally-found
    /// diagnostic uses — so a caret underlines the reported position over the
    /// real source line instead of the bare `(line, col)` the simulator sent.
    ///
    /// When no position prefix was recognised ([`line`](Self::line) is `None`),
    /// the caret points at the start of the source; the message still renders.
    /// The result is a multi-line block suitable for a log or an editor's error
    /// panel.
    #[must_use]
    pub fn render(&self, source: &str) -> String {
        sl_lsl::render_grid_error(
            source,
            self.line.unwrap_or(1),
            self.character_column(source),
            sl_lsl::Severity::Error,
            &self.message,
        )
    }
}

/// Parses a leading `(line, col)` position (e.g. `"(4, 20) : ERROR : message"`,
/// as Second Life and OpenSim emit), returning the zero-based `(line, col)`,
/// the column's unit (bytes for Second Life's `(4, 20)`, characters for
/// OpenSim's `(4,20)`) and the message with the prefix stripped. The message
/// keeps whatever follows the closing paren (minus a leading `:`/whitespace).
fn parse_paren_position(s: &str) -> Option<(u32, u32, ColumnUnit, String)> {
    let rest = s.strip_prefix('(')?;
    let (inside, after) = rest.split_once(')')?;
    let unit = if inside.contains(", ") {
        ColumnUnit::Bytes
    } else {
        ColumnUnit::Characters
    };
    let mut nums = inside.split(',');
    let line = zero_based(nums.next()?)?;
    let column = zero_based(nums.next()?)?;
    let message = after
        .trim_start_matches(|c: char| c == ':' || c.is_whitespace())
        .to_owned();
    Some((line, column, unit, message))
}

/// One number of a `(line, col)` position, a negative one (XEngine's
/// `(2,-1) Unexpected EOF`) read as zero.
fn zero_based(number: &str) -> Option<u32> {
    let number = number.trim().parse::<i64>().ok()?;
    u32::try_from(number.max(0)).ok()
}

/// Parses a leading Luau `:line:` position (e.g. `":2: Expected identifier"`, as
/// Second Life's Luau compiler emits, the chunk name left empty), returning
/// `(line, message)` with the prefix stripped.
fn parse_luau_position(s: &str) -> Option<(u32, String)> {
    let rest = s.strip_prefix(':')?;
    let (line, message) = rest.split_once(':')?;
    let line = line.trim().parse::<u32>().ok()?;
    Some((line, message.trim_start().to_owned()))
}

/// Parses a leading `line:col:` position (e.g. `"12:3: message"`), returning
/// `(line, col, message)` with the prefix stripped.
fn parse_colon_position(s: &str) -> Option<(u32, u32, String)> {
    let mut parts = s.splitn(3, ':');
    let line = parts.next()?.trim().parse::<u32>().ok()?;
    let column = parts.next()?.trim().parse::<u32>().ok()?;
    let message = parts.next()?.trim_start().to_owned();
    Some((line, column, message))
}

/// A compilable default LSL script body, matching what a viewer's "New Script"
/// leaves in a fresh item (the classic Second Life starter). Handy for seeding a
/// body through [`Command::UploadScript`](crate::Command::UploadScript) so an
/// empty (non-compiling) source is never uploaded. Creating an item with
/// [`Session::create_inventory_item`](crate::Session::create_inventory_item)
/// already gets the simulator's own default body; this is for the explicit-seed
/// path.
pub const DEFAULT_LSL_SCRIPT: &str = "default\n\
    {\n\
    \x20   state_entry()\n\
    \x20   {\n\
    \x20       llSay(0, \"Hello, Avatar!\");\n\
    \x20   }\n\
    \n\
    \x20   touch_start(integer total_number)\n\
    \x20   {\n\
    \x20       llSay(0, \"Touched.\");\n\
    \x20   }\n\
    }\n";

/// A compilable default Lua/SLua script body — a comment-only program, which is
/// valid Luau (unlike an empty LSL script, an empty Luau program compiles). Used
/// like [`DEFAULT_LSL_SCRIPT`] to seed a non-empty body for a `luau`
/// [`ScriptTarget`] upload.
pub const DEFAULT_LUAU_SCRIPT: &str = "-- SLua script\n";

#[cfg(test)]
mod tests {
    use super::{
        AlertInfo, ChatChannel, ColumnUnit, PermissionRole, ScriptCompileError,
        ScriptControlAction, ScriptDialog, ScriptLanguage, ScriptPermissions, ScriptTarget,
    };
    use pretty_assertions::assert_eq;

    #[test]
    fn a_reply_is_cut_to_what_the_label_field_carries_at_a_character() {
        assert_eq!(ScriptDialog::fit_reply("Two"), "Two");
        let ascii = "x".repeat(300);
        assert_eq!(ScriptDialog::fit_reply(&ascii).len(), 254);
        // 'ä' is two bytes: 127 of them fill 254, a 128th does not fit.
        let wide = "ä".repeat(200);
        assert_eq!(ScriptDialog::fit_reply(&wide), "ä".repeat(127));
        // '€' is three bytes: 84 fill 252, and a cut never splits one.
        let euro = "€".repeat(100);
        assert_eq!(ScriptDialog::fit_reply(&euro), "€".repeat(84));
    }

    /// Second Life's `ExtraParams` is a serialized LLSD map, `<? LLSD/XML ?>`
    /// XML as its `LinkFailed` sends it (measured on aditi): read by name, in
    /// name order, each value as text.
    #[test]
    fn alert_parameters_read_a_serialized_map() {
        let info = AlertInfo {
            message: "RegionRestartMinutes".to_owned(),
            extra_params: "<? LLSD/XML ?>\n<llsd><map><key>NAME</key><string>Mauve</string>\
                           <key>MINUTES</key><integer>5</integer></map></llsd>\n"
                .to_owned(),
        };
        assert_eq!(
            info.parameters(),
            vec![
                ("MINUTES".to_owned(), "5".to_owned()),
                ("NAME".to_owned(), "Mauve".to_owned()),
            ]
        );
    }

    /// No parameters, or a blob that is not a map, reads as none.
    #[test]
    fn alert_parameters_of_nothing_are_none() {
        for blob in ["", "  ", "not llsd at all", "<llsd><array/></llsd>"] {
            let info = AlertInfo {
                message: "Key".to_owned(),
                extra_params: blob.to_owned(),
            };
            assert_eq!(info.parameters(), Vec::new(), "{blob:?}");
        }
    }

    #[test]
    fn permission_role_classifies_representative_flags() {
        // The three cooperation flags: the runtime routes inputs / camera.
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::TAKE_CONTROLS),
            Some(PermissionRole::Cooperation)
        );
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::TRACK_CAMERA),
            Some(PermissionRole::Cooperation)
        );
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::CONTROL_CAMERA),
            Some(PermissionRole::Cooperation)
        );
        // Representative record-only flags, including `TELEPORT` (enforced
        // server-side, not a client action — see `PermissionRole`).
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::DEBIT),
            Some(PermissionRole::RecordOnly)
        );
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::TELEPORT),
            Some(PermissionRole::RecordOnly)
        );
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::OVERRIDE_ANIMATIONS),
            Some(PermissionRole::RecordOnly)
        );
        // Not exactly one recognised flag bit: zero, two bits at once, an
        // unknown bit (`1 << 0` is reserved/unused in the LSL constants).
        assert_eq!(PermissionRole::for_flag(0), None);
        assert_eq!(
            PermissionRole::for_flag(ScriptPermissions::DEBIT | ScriptPermissions::TAKE_CONTROLS),
            None
        );
        assert_eq!(PermissionRole::for_flag(1 << 0), None);
    }

    #[test]
    fn script_control_action_maps_to_take_controls_flag() {
        assert!(ScriptControlAction::Take.takes_controls());
        assert!(!ScriptControlAction::Release.takes_controls());
        assert_eq!(
            ScriptControlAction::from_take_controls(true),
            ScriptControlAction::Take
        );
        assert_eq!(
            ScriptControlAction::from_take_controls(false),
            ScriptControlAction::Release
        );
        // The action round-trips bit-identically to the historical `bool`.
        for action in [ScriptControlAction::Take, ScriptControlAction::Release] {
            assert_eq!(
                ScriptControlAction::from_take_controls(action.takes_controls()),
                action
            );
        }
    }

    #[test]
    fn chat_channel_round_trips_raw_i32() {
        // The typed channel wraps the raw wire `i32` bit-identically, including
        // the negative hidden channels scripts use for dialog replies.
        for raw in [0_i32, 5, -1234, i32::MIN, i32::MAX] {
            assert_eq!(ChatChannel(raw).0, raw);
        }
    }

    #[test]
    fn script_target_wire_round_trips() {
        for target in [ScriptTarget::Lsl2, ScriptTarget::Mono, ScriptTarget::Luau] {
            assert_eq!(ScriptTarget::from_wire(target.to_wire()), Some(target));
        }
        assert_eq!(ScriptTarget::Luau.to_wire(), "luau");
        // An unknown backend (e.g. one LL adds later) is not silently coerced.
        assert_eq!(ScriptTarget::from_wire("lso2"), None);
        assert_eq!(ScriptTarget::from_wire(""), None);
    }

    #[test]
    fn script_language_subtype_and_item_flags() {
        assert_eq!(ScriptLanguage::Lsl.subtype(), 0);
        assert_eq!(ScriptLanguage::Luau.subtype(), 1);
        assert_eq!(ScriptLanguage::from_subtype(0), Some(ScriptLanguage::Lsl));
        assert_eq!(ScriptLanguage::from_subtype(1), Some(ScriptLanguage::Luau));
        assert_eq!(ScriptLanguage::from_subtype(2), None);
        // The subtype lives in the low byte of the item flags; higher bits are
        // other flag bits and must be ignored.
        assert_eq!(
            ScriptLanguage::from_item_flags(0xff00 | 0x01),
            Some(ScriptLanguage::Luau)
        );
        assert_eq!(
            ScriptLanguage::from_item_flags(0xdead_0000),
            Some(ScriptLanguage::Lsl)
        );
    }

    #[test]
    fn script_compile_error_parses_opensim_and_mono_formats() {
        // Second Life's answer for a fault on line 5, column 21 (measured on
        // aditi, script-compile 2026-10-24): zero-based on the wire.
        let second_life = ScriptCompileError::parse("(4, 20) : ERROR : Syntax error\n");
        assert_eq!(second_life.line, Some(5));
        assert_eq!(second_life.column, Some(21));
        assert_eq!(second_life.message, "ERROR : Syntax error");
        assert_eq!(second_life.raw, "(4, 20) : ERROR : Syntax error\n");

        // YEngine's form of the same, also zero-based.
        let yengine = ScriptCompileError::parse("(4,20) Error: invalid operand token");
        assert_eq!(yengine.line, Some(5));
        assert_eq!(yengine.column, Some(21));
        assert_eq!(yengine.message, "Error: invalid operand token");

        // XEngine's C# compiler, and its end of file at column -1.
        let xengine = ScriptCompileError::parse(
            "(5,8): Error CS0103: The name `y' does not exist in the current context\n",
        );
        assert_eq!((xengine.line, xengine.column), (Some(6), Some(9)));
        let eof = ScriptCompileError::parse("(2,-1) Unexpected EOF");
        assert_eq!((eof.line, eof.column), (Some(3), Some(1)));
        assert_eq!(eof.message, "Unexpected EOF");

        // Units: Second Life's spaced form counts bytes, OpenSim's characters.
        assert_eq!(second_life.column_unit, ColumnUnit::Bytes);
        assert_eq!(yengine.column_unit, ColumnUnit::Characters);
        assert_eq!(xengine.column_unit, ColumnUnit::Characters);

        // An empty source: line and column zero, the first of the file.
        let empty = ScriptCompileError::parse("(0, 0) : ERROR : Syntax error");
        assert_eq!((empty.line, empty.column), (Some(1), Some(1)));

        // Second Life's Luau compiler: a one-based line, no column.
        let luau =
            ScriptCompileError::parse(":2: Expected identifier when parsing expression, got <eof>");
        assert_eq!(luau.line, Some(2));
        assert_eq!(luau.column, None);
        assert_eq!(
            luau.message,
            "Expected identifier when parsing expression, got <eof>"
        );

        // `line:col:` position.
        let colon = ScriptCompileError::parse("12:3: unexpected token");
        assert_eq!(colon.line, Some(12));
        assert_eq!(colon.column, Some(3));
        assert_eq!(colon.message, "unexpected token");

        // No recognised position — whole (trimmed) string is the message, raw
        // preserved verbatim.
        let plain = ScriptCompileError::parse("  could not compile  ");
        assert_eq!(plain.line, None);
        assert_eq!(plain.column, None);
        assert_eq!(plain.message, "could not compile");
        assert_eq!(plain.raw, "  could not compile  ");
    }

    /// Three two-byte characters before a fault (measured on both grids,
    /// script-compile 2026-10-24): Second Life names byte 42 of the line,
    /// OpenSim character 39, and both are the `;` at character 39.
    #[test]
    fn a_byte_column_is_put_in_characters() {
        let source = "default\n{\n    state_entry()\n    {\n        \
                      string s = \"äöü\"; integer x = ;\n    }\n}\n";
        let second_life = ScriptCompileError::parse("(4, 41) : ERROR : Syntax error\n");
        assert_eq!(second_life.column, Some(42));
        assert_eq!(second_life.character_column(source), Some(39));
        let opensim = ScriptCompileError::parse("(4,38) Error: invalid operand token");
        assert_eq!(opensim.character_column(source), Some(39));
        let line = source.lines().nth(4).unwrap_or_default();
        assert_eq!(line.chars().nth(38), Some(';'));

        // A column inside a character is that character's; one past the
        // line's end counts on in bytes; a line the source lacks keeps it.
        let inside = ScriptCompileError::parse("(0, 2) : ERROR : x");
        assert_eq!(inside.character_column("äöü"), Some(2));
        let past = ScriptCompileError::parse("(0, 8) : ERROR : x");
        assert_eq!(past.character_column("äöü"), Some(6));
        let elsewhere = ScriptCompileError::parse("(9, 3) : ERROR : x");
        assert_eq!(elsewhere.character_column("äöü"), Some(4));
        // The rendered caret sits under the `;`.
        assert!(second_life.render(source).contains("--> 5:39"));
    }

    #[test]
    fn script_compile_error_renders_against_source() {
        // A grid error at line 3, column 5 (`(2, 4)` on the wire) renders
        // through sl-lsl's renderer: the header, the `-->` locator, the real
        // source line and a caret.
        let source = "default\n{\n    bogus();\n}\n";
        let error = ScriptCompileError::parse("(2, 4): ERROR: Syntax error");
        let rendered = error.render(source);
        assert!(rendered.contains("error: ERROR: Syntax error"));
        assert!(rendered.contains("--> 3:5"));
        assert!(rendered.contains("    bogus();"));
        assert!(rendered.contains('^'));

        // With no recognised position the message still renders (caret at the
        // source start).
        let positionless = ScriptCompileError::parse("could not compile");
        let rendered = positionless.render(source);
        assert!(rendered.contains("error: could not compile"));
        assert!(rendered.contains("--> 1:1"));
    }
}
