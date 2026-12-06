//! Chat and instant messaging value types.

use super::{AgentOrObjectKey, AssetType, InventoryItemOrFolderKey, Maturity};
use sl_types::key::{
    AgentKey, GroupKey, GroupRoleKey, InventoryFolderKey, InventoryKey, ObjectKey,
};
use sl_types::lsl::Vector;
use sl_types::map::RegionCoordinates;
use sl_wire::RegionHandle;
use uuid::Uuid;

/// The kind of a chat message, from the `Type`/`ChatType` byte shared by
/// `ChatFromViewer` (outgoing) and `ChatFromSimulator` (incoming).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ChatType {
    /// Whisper: a reduced (10 m) range.
    Whisper,
    /// Normal local say: the default (20 m) range.
    Normal,
    /// Shout: an extended (100 m) range.
    Shout,
    /// "Start typing" animation trigger (no text).
    StartTyping,
    /// "Stop typing" animation trigger (no text).
    StopTyping,
    /// A debug-channel message (script errors; channel `2147483647`).
    DebugChannel,
    /// A region-wide message.
    Region,
    /// A message from an object to its owner.
    Owner,
    /// A directed message to a single agent (`llRegionSayTo`).
    Direct,
    /// An unrecognised type byte, preserved verbatim.
    Unknown(u8),
}

impl ChatType {
    /// Classifies a `Type`/`ChatType` byte.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Self {
        match byte {
            0 => Self::Whisper,
            1 => Self::Normal,
            2 => Self::Shout,
            4 => Self::StartTyping,
            5 => Self::StopTyping,
            6 => Self::DebugChannel,
            7 => Self::Region,
            8 => Self::Owner,
            9 => Self::Direct,
            other => Self::Unknown(other),
        }
    }

    /// The wire byte for this chat type.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Whisper => 0,
            Self::Normal => 1,
            Self::Shout => 2,
            Self::StartTyping => 4,
            Self::StopTyping => 5,
            Self::DebugChannel => 6,
            Self::Region => 7,
            Self::Owner => 8,
            Self::Direct => 9,
            Self::Unknown(other) => other,
        }
    }
}

/// The error from converting a [`ChatType`] that is not a chat *volume* into an
/// [`sl_types::chat::ChatVolume`]. Only [`ChatType::Whisper`],
/// [`ChatType::Normal`], [`ChatType::Shout`], and [`ChatType::Region`] are
/// volumes; the typing/debug/owner/direct/unknown types have no volume.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize,
)]
#[error("chat type {chat_type:?} is not a chat volume")]
#[non_exhaustive]
pub struct ChatTypeNotAVolume {
    /// The chat type that has no [`sl_types::chat::ChatVolume`] equivalent.
    pub chat_type: ChatType,
}

/// A [`sl_types::chat::ChatVolume`] is a strict subset of the richer
/// [`ChatType`] — every volume maps to exactly one chat type. We keep
/// [`ChatType`] (it also models the typing/debug/owner/direct types a volume
/// cannot express) and provide this lossless widening conversion.
impl From<sl_types::chat::ChatVolume> for ChatType {
    fn from(volume: sl_types::chat::ChatVolume) -> Self {
        match volume {
            sl_types::chat::ChatVolume::Whisper => Self::Whisper,
            sl_types::chat::ChatVolume::Say => Self::Normal,
            sl_types::chat::ChatVolume::Shout => Self::Shout,
            sl_types::chat::ChatVolume::RegionSay => Self::Region,
        }
    }
}

/// Narrowing a [`ChatType`] back to an [`sl_types::chat::ChatVolume`] is
/// fallible: only the four volume types ([`ChatType::Whisper`],
/// [`ChatType::Normal`], [`ChatType::Shout`], [`ChatType::Region`]) have a
/// volume; every other type yields [`ChatTypeNotAVolume`].
impl TryFrom<ChatType> for sl_types::chat::ChatVolume {
    type Error = ChatTypeNotAVolume;

    fn try_from(chat_type: ChatType) -> Result<Self, Self::Error> {
        match chat_type {
            ChatType::Whisper => Ok(Self::Whisper),
            ChatType::Normal => Ok(Self::Say),
            ChatType::Shout => Ok(Self::Shout),
            ChatType::Region => Ok(Self::RegionSay),
            ChatType::StartTyping
            | ChatType::StopTyping
            | ChatType::DebugChannel
            | ChatType::Owner
            | ChatType::Direct
            | ChatType::Unknown(_) => Err(ChatTypeNotAVolume { chat_type }),
        }
    }
}

/// What kind of source produced a chat message, from the `SourceType` byte of
/// `ChatFromSimulator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ChatSourceType {
    /// The system / region (no avatar or object).
    System,
    /// An avatar.
    Agent,
    /// An in-world object.
    Object,
    /// An unrecognised source-type byte, preserved verbatim.
    Unknown(u8),
}

impl ChatSourceType {
    /// Classifies a `SourceType` byte.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Self {
        match byte {
            0 => Self::System,
            1 => Self::Agent,
            2 => Self::Object,
            other => Self::Unknown(other),
        }
    }
}

/// The source of a chat message — the `SourceID` and `SourceType` bytes of
/// `ChatFromSimulator` folded into one discriminated value, so the id is typed
/// by its kind and an illegal `(type, id)` pairing cannot be represented.
///
/// The system case carries no id (the wire `SourceID` is nil); an unrecognised
/// source-type byte preserves both the raw type byte and the raw id verbatim so
/// a decode/encode round trip is lossless.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ChatSource {
    /// The system / region (no avatar or object); the wire `SourceID` is nil.
    System,
    /// An avatar spoke.
    Agent(AgentKey),
    /// An in-world object spoke.
    Object(ObjectKey),
    /// An unrecognised source-type byte, with its raw `SourceType` and `SourceID`
    /// preserved verbatim.
    Unknown {
        /// The raw, unrecognised `SourceType` byte.
        source_type: u8,
        /// The raw `SourceID` UUID.
        source_id: Uuid,
    },
}

impl ChatSource {
    /// Builds a [`ChatSource`] from the wire's `SourceType` byte and `SourceID`,
    /// typing the id by its kind (see [`ChatSourceType`]).
    #[must_use]
    pub fn from_wire(source_type: u8, source_id: Uuid) -> Self {
        match ChatSourceType::from_u8(source_type) {
            ChatSourceType::System => Self::System,
            ChatSourceType::Agent => Self::Agent(AgentKey::from(source_id)),
            ChatSourceType::Object => Self::Object(ObjectKey::from(source_id)),
            ChatSourceType::Unknown(byte) => Self::Unknown {
                source_type: byte,
                source_id,
            },
        }
    }

    /// The `SourceType` wire byte for this source.
    #[must_use]
    pub const fn source_type_byte(&self) -> u8 {
        match self {
            Self::System => 0,
            Self::Agent(_) => 1,
            Self::Object(_) => 2,
            Self::Unknown { source_type, .. } => *source_type,
        }
    }

    /// The `SourceID` wire UUID for this source ([`Uuid::nil`] for the system).
    #[must_use]
    pub const fn source_id(&self) -> Uuid {
        match self {
            Self::System => Uuid::nil(),
            Self::Agent(agent) => agent.uuid(),
            Self::Object(object) => object.uuid(),
            Self::Unknown { source_id, .. } => *source_id,
        }
    }

    /// The typed agent-or-object key when the source is a recognised avatar or
    /// object, or `None` for the system or an unrecognised source type.
    #[must_use]
    pub const fn agent_or_object(&self) -> Option<AgentOrObjectKey> {
        match self {
            Self::Agent(agent) => Some(AgentOrObjectKey::Agent(*agent)),
            Self::Object(object) => Some(AgentOrObjectKey::Object(*object)),
            Self::System | Self::Unknown { .. } => None,
        }
    }

    /// The object key when an in-world object (or a worn attachment) spoke, and
    /// `None` for every other source. What a consumer that has to look the
    /// speaker up in the object cache needs — the RLV admission test's
    /// temporary-attachment clause, above all.
    #[must_use]
    pub const fn object_key(&self) -> Option<ObjectKey> {
        match self {
            Self::Object(object) => Some(*object),
            Self::System | Self::Agent(_) | Self::Unknown { .. } => None,
        }
    }
}

/// Whether a chat message was audible at the listener, from the `Audible` byte
/// of `ChatFromSimulator` (a signed value: `-1`/`255` means not audible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ChatAudible {
    /// Not audible (out of range); the message text may be elided.
    Not,
    /// Barely audible (at the edge of range).
    Barely,
    /// Fully audible.
    Fully,
    /// An unrecognised audibility byte, preserved verbatim.
    Unknown(u8),
}

impl ChatAudible {
    /// Classifies an `Audible` byte (`255`/`-1` = not, `0` = barely, `1` = fully).
    #[must_use]
    pub const fn from_u8(byte: u8) -> Self {
        match byte {
            255 => Self::Not,
            0 => Self::Barely,
            1 => Self::Fully,
            other => Self::Unknown(other),
        }
    }
}

/// A chat message received from the simulator, parsed from `ChatFromSimulator`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChatMessage {
    /// The display name of the speaker (avatar legacy name or object name).
    pub from_name: String,
    /// The speaker — the source id and source-type folded into one typed value
    /// (an avatar, an object, the system, or an unrecognised source type).
    pub source: ChatSource,
    /// For an object speaker, its owner's agent id; `None` otherwise.
    pub owner_id: Option<Uuid>,
    /// The chat type (whisper / normal / shout / …).
    pub chat_type: ChatType,
    /// Whether the message was audible at the listener.
    pub audible: ChatAudible,
    /// The speaker's position, in metres, in the coordinates of the region
    /// that sent the line. That is the listener's own region but for a line
    /// said just over a border, which a grid may send down the child circuit
    /// of the speaker's region and state in that region's coordinates.
    pub position: RegionCoordinates,
    /// The message text (UTF-8, with any trailing NUL padding removed).
    pub message: String,
}

/// The kind of an instant message, from the `Dialog` byte of
/// `ImprovedInstantMessage` (the `EInstantMessage` enum in the protocol). Only
/// the commonly handled dialogs are named; the rest are preserved verbatim via
/// [`ImDialog::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum ImDialog {
    /// An ordinary 1:1 instant message (`IM_NOTHING_SPECIAL`).
    Message,
    /// A modal message box from an object (`IM_MESSAGEBOX`).
    MessageBox,
    /// A group invitation (`IM_GROUP_INVITATION`).
    GroupInvitation,
    /// An inventory item offered to the agent (`IM_INVENTORY_OFFERED`).
    InventoryOffered,
    /// An inventory offer was accepted (`IM_INVENTORY_ACCEPTED`).
    InventoryAccepted,
    /// An inventory offer was declined (`IM_INVENTORY_DECLINED`).
    InventoryDeclined,
    /// An inventory item offered by a task/object (`IM_TASK_INVENTORY_OFFERED`).
    TaskInventoryOffered,
    /// An object's inventory offer was accepted (`IM_TASK_INVENTORY_ACCEPTED`).
    TaskInventoryAccepted,
    /// An object's inventory offer was declined (`IM_TASK_INVENTORY_DECLINED`).
    TaskInventoryDeclined,
    /// A participant was added to a group/conference session
    /// (`IM_SESSION_INVITE` / OpenMetaverse `SessionAdd`).
    SessionAdd,
    /// An offline participant was added to a session (`IM_SESSION_P2P_INVITE` /
    /// OpenMetaverse `SessionOfflineAdd`).
    SessionOfflineAdd,
    /// A request to start a group IM session (`IM_SESSION_GROUP_START`); the
    /// session id is the group id.
    SessionGroupStart,
    /// A request to start an ad-hoc conference IM session
    /// (`IM_SESSION_CONFERENCE_START`).
    SessionConferenceStart,
    /// A message within a group or conference session (`IM_SESSION_SEND`).
    SessionSend,
    /// A participant left / was dropped from a session (`IM_SESSION_LEAVE` /
    /// OpenMetaverse `SessionDrop`).
    SessionLeave,
    /// A message from an in-world object/task (`IM_FROM_TASK`).
    FromTask,
    /// A "do not disturb" auto-response (`IM_DO_NOT_DISTURB_AUTO_RESPONSE`).
    DoNotDisturbAutoResponse,
    /// A teleport offer / lure (`IM_LURE_USER`).
    LureUser,
    /// A teleport offer was accepted (`IM_LURE_ACCEPTED`).
    LureAccepted,
    /// A teleport offer was declined (`IM_LURE_DECLINED`).
    LureDeclined,
    /// A request to be teleported to the sender (`IM_TELEPORT_REQUEST`).
    TeleportRequest,
    /// A request to open a URL (`IM_GOTO_URL`).
    GotoUrl,
    /// A group notice (`IM_GROUP_NOTICE`).
    GroupNotice,
    /// A group notice the agent asked for again from the group's notice list
    /// (`IM_GROUP_NOTICE_REQUESTED`): the same body as a
    /// [`GroupNotice`](Self::GroupNotice), but no news.
    GroupNoticeRequested,
    /// A friendship offer (`IM_FRIENDSHIP_OFFERED`).
    FriendshipOffered,
    /// A friendship offer was accepted (`IM_FRIENDSHIP_ACCEPTED`).
    FriendshipAccepted,
    /// A friendship offer was declined (`IM_FRIENDSHIP_DECLINED_DEPRECATED`).
    /// "Deprecated" only in the reference viewer's constant name — both
    /// OpenSim and Second Life still relay a decline to the offerer as an IM
    /// with this dialog.
    FriendshipDeclined,
    /// A group-membership invitation was accepted
    /// (`IM_GROUP_INVITATION_ACCEPT`) — the reply the invitee sends back to the
    /// group to join it.
    GroupInvitationAccept,
    /// A group-membership invitation was declined
    /// (`IM_GROUP_INVITATION_DECLINE`).
    GroupInvitationDecline,
    /// The correspondent started typing (`IM_TYPING_START`).
    TypingStart,
    /// The correspondent stopped typing (`IM_TYPING_STOP`).
    TypingStop,
    /// An unrecognised dialog byte, preserved verbatim.
    Unknown(u8),
}

impl ImDialog {
    /// Classifies a `Dialog` byte.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Self {
        match byte {
            0 => Self::Message,
            1 => Self::MessageBox,
            3 => Self::GroupInvitation,
            4 => Self::InventoryOffered,
            5 => Self::InventoryAccepted,
            6 => Self::InventoryDeclined,
            9 => Self::TaskInventoryOffered,
            10 => Self::TaskInventoryAccepted,
            11 => Self::TaskInventoryDeclined,
            13 => Self::SessionAdd,
            14 => Self::SessionOfflineAdd,
            15 => Self::SessionGroupStart,
            16 => Self::SessionConferenceStart,
            17 => Self::SessionSend,
            18 => Self::SessionLeave,
            19 => Self::FromTask,
            20 => Self::DoNotDisturbAutoResponse,
            22 => Self::LureUser,
            23 => Self::LureAccepted,
            24 => Self::LureDeclined,
            26 => Self::TeleportRequest,
            28 => Self::GotoUrl,
            32 => Self::GroupNotice,
            35 => Self::GroupInvitationAccept,
            36 => Self::GroupInvitationDecline,
            37 => Self::GroupNoticeRequested,
            38 => Self::FriendshipOffered,
            39 => Self::FriendshipAccepted,
            40 => Self::FriendshipDeclined,
            41 => Self::TypingStart,
            42 => Self::TypingStop,
            other => Self::Unknown(other),
        }
    }

    /// The wire byte for this dialog.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Message => 0,
            Self::MessageBox => 1,
            Self::GroupInvitation => 3,
            Self::InventoryOffered => 4,
            Self::InventoryAccepted => 5,
            Self::InventoryDeclined => 6,
            Self::TaskInventoryOffered => 9,
            Self::TaskInventoryAccepted => 10,
            Self::TaskInventoryDeclined => 11,
            Self::SessionAdd => 13,
            Self::SessionOfflineAdd => 14,
            Self::SessionGroupStart => 15,
            Self::SessionConferenceStart => 16,
            Self::SessionSend => 17,
            Self::SessionLeave => 18,
            Self::FromTask => 19,
            Self::DoNotDisturbAutoResponse => 20,
            Self::LureUser => 22,
            Self::LureAccepted => 23,
            Self::LureDeclined => 24,
            Self::TeleportRequest => 26,
            Self::GotoUrl => 28,
            Self::GroupNotice => 32,
            Self::GroupInvitationAccept => 35,
            Self::GroupInvitationDecline => 36,
            Self::GroupNoticeRequested => 37,
            Self::FriendshipOffered => 38,
            Self::FriendshipAccepted => 39,
            Self::FriendshipDeclined => 40,
            Self::TypingStart => 41,
            Self::TypingStop => 42,
            Self::Unknown(other) => other,
        }
    }

    /// Whether an instant message with this dialog states its sender's
    /// position, as the reference viewer sends it. Its conversational messages
    /// — an ordinary IM and a session's messages, typing indicators, leaving a
    /// session and the do-not-disturb reply — go through `pack_instant_message`'s
    /// default arguments and state the origin; everything else (offers and
    /// their answers, a teleport request, a friendship offer, a group notice or
    /// invitation answer, a session start) is sent with
    /// `gAgent.getPositionAgent()`.
    pub(crate) const fn states_sender_position(self) -> bool {
        !matches!(
            self,
            Self::Message
                | Self::SessionSend
                | Self::SessionLeave
                | Self::TypingStart
                | Self::TypingStop
                | Self::DoNotDisturbAutoResponse
        )
    }
}

/// An instant message received from the simulator, parsed from
/// `ImprovedInstantMessage`. Many fields are dialog-dependent (notably
/// [`InstantMessage::id`] and [`InstantMessage::binary_bucket`]); see
/// [`ImDialog`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InstantMessage {
    /// The sender's agent id.
    pub from_agent_id: AgentKey,
    /// The sender's display name (with any trailing NUL padding removed).
    pub from_agent_name: String,
    /// The recipient's agent id (this agent for a direct IM, or a group id).
    pub to_agent_id: AgentKey,
    /// The dialog (sub-type) of the message.
    pub dialog: ImDialog,
    /// Whether the message came from a group (rather than an agent).
    pub from_group: bool,
    /// The source region's id (`None` if not provided).
    pub region_id: Option<Uuid>,
    /// The sender's region-local position, in metres.
    pub position: RegionCoordinates,
    /// Whether the message was stored-and-forwarded while the agent was offline.
    pub offline: bool,
    /// The sender's timestamp as a Unix time in seconds (`None` when unset on
    /// the wire — the `0` sentinel; the simulator often fills it).
    pub timestamp: Option<u32>,
    /// A dialog-dependent id: the IM session id for chats, or a transaction id
    /// for offers.
    pub id: Uuid,
    /// The parent estate id of the source.
    pub parent_estate_id: u32,
    /// The message text (UTF-8, with any trailing NUL padding removed).
    pub message: String,
    /// Dialog-dependent binary payload (e.g. an inventory offer's asset type and
    /// item id, a group invite's role and fee). Empty for an ordinary IM.
    pub binary_bucket: Vec<u8>,
}

impl InstantMessage {
    /// Decodes the inventory-offer descriptor from this message's binary bucket,
    /// for an [`ImDialog::InventoryOffered`] or [`ImDialog::TaskInventoryOffered`]
    /// message.
    ///
    /// An agent's offer's bucket is `[asset-type byte] ++ [16-byte item/folder
    /// id]` (a folder offer leads with [`AssetType::Folder`]). An object's
    /// (`TaskInventoryOffered`) is the asset-type byte alone — both grids send
    /// it so, and the reference (`llimprocessing.cpp`) reads it so: nothing is
    /// in the recipient's inventory until the offer is accepted, so there is
    /// no id to name. Returns `None` for any other dialog or a malformed
    /// bucket.
    #[must_use]
    pub fn inventory_offer(&self) -> Option<InventoryOffer> {
        let from_task = match self.dialog {
            ImDialog::InventoryOffered => false,
            ImDialog::TaskInventoryOffered => true,
            _ => return None,
        };
        let type_byte = *self.binary_bucket.first()?;
        let asset_type = AssetType::from_code(i32::from(type_byte));
        let item_id = match self.binary_bucket.get(1..17) {
            Some(id_bytes) => {
                let id = Uuid::from_bytes(id_bytes.try_into().ok()?);
                // A whole-folder offer leads with `AssetType::Folder`;
                // otherwise the id is a single inventory item.
                Some(if matches!(asset_type, AssetType::Folder) {
                    InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(id))
                } else {
                    InventoryItemOrFolderKey::Item(InventoryKey::from(id))
                })
            }
            None if from_task && self.binary_bucket.len() == 1 => None,
            None => return None,
        };
        Some(InventoryOffer {
            asset_type,
            item_id,
            transaction_id: self.id,
            from_agent_id: self.from_agent_id,
            from_task,
        })
    }

    /// Decodes where a teleport offer ([`ImDialog::LureUser`]) leads, from the
    /// text Second Life puts in the offer's binary bucket:
    ///
    /// ```text
    /// global_x|global_y|x|y|z|look_x|look_y|look_z|rating
    /// ```
    ///
    /// — the destination region's south-west corner in global metres, the
    /// landing position and facing within it in whole metres, and the region's
    /// rating as `PG`, `M` or `A` (padded with a space). The rating is what a
    /// viewer warns with before the offer is accepted.
    ///
    /// Returns `None` for any other dialog and for a bucket that does not read
    /// this way — OpenSim's offers carry an empty one, and state the place in
    /// the lure id instead.
    #[must_use]
    pub fn lure_destination(&self) -> Option<LureDestination> {
        if !matches!(self.dialog, ImDialog::LureUser) {
            return None;
        }
        let text = core::str::from_utf8(&self.binary_bucket).ok()?;
        let mut fields = text.trim_end_matches('\0').split('|');
        let global_x: u32 = bucket_number(&mut fields)?;
        let global_y: u32 = bucket_number(&mut fields)?;
        // Whole metres within a region, then the components of a facing: all
        // far inside the range an `f32` holds exactly.
        let mut metres = || bucket_number::<i16>(&mut fields).map(f32::from);
        let (x, y, z) = (metres()?, metres()?, metres()?);
        let (look_x, look_y, look_z) = (metres()?, metres()?, metres()?);
        let maturity = Maturity::from_login_access(fields.next().map(str::trim));
        Some(LureDestination {
            region_handle: RegionHandle::from_global(global_x, global_y),
            position: RegionCoordinates::new(x, y, z),
            look_at: Vector {
                x: look_x,
                y: look_y,
                z: look_z,
            },
            maturity,
        })
    }

    /// Decodes a received **group notice** ([`ImDialog::GroupNotice`], or one asked
    /// for again, [`ImDialog::GroupNoticeRequested`]) into the
    /// pieces a viewer displays: the posting group, the sender's name, the subject
    /// and body, the timestamp, and the optional inventory attachment descriptor.
    ///
    /// The notice's [`message`](Self::message) is `subject|body` — the simulator
    /// joins the two with a `|` (a body with its own `|`s keeps them, only the
    /// first splits). The [`binary_bucket`](Self::binary_bucket) is the reference
    /// `notice_bucket_full_t`:
    ///
    /// ```text
    /// [0]      has_inventory (0 / 1)
    /// [1]      attachment asset type (LLAssetType code)
    /// [2..18]  group id (16 bytes)
    /// [18..]   attachment item name (NUL-terminated UTF-8)
    /// ```
    ///
    /// The group id comes from the bucket; a bucket too short to hold the 18-byte
    /// header falls back to [`from_agent_id`](Self::from_agent_id) (OpenSim sets
    /// the notice IM's sender to the group id). Returns `None` for any other
    /// dialog.
    #[must_use]
    pub fn group_notice(&self) -> Option<GroupNoticeReceived> {
        if !matches!(
            self.dialog,
            ImDialog::GroupNotice | ImDialog::GroupNoticeRequested
        ) {
            return None;
        }
        // `subject|body`; a body containing `|`s keeps them (only the first splits).
        let (subject, body) = match self.message.split_once('|') {
            Some((subject, body)) => (subject.to_owned(), body.to_owned()),
            None => (self.message.clone(), String::new()),
        };
        // The group id lives in the bucket header; fall back to the sender id
        // (the group id under OpenSim's notice IM) when the bucket is truncated.
        let group_id = self
            .binary_bucket
            .get(2..18)
            .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
            .map_or_else(
                || GroupKey::from(self.from_agent_id.uuid()),
                |bytes| GroupKey::from(Uuid::from_bytes(bytes)),
            );
        let has_inventory = self.binary_bucket.first().is_some_and(|byte| *byte != 0);
        let attachment = if has_inventory {
            let asset_type = self
                .binary_bucket
                .get(1)
                .map_or(AssetType::Texture, |byte| {
                    AssetType::from_code(i32::from(*byte))
                });
            // The item name is the NUL-terminated tail after the 18-byte header.
            let item_name = self
                .binary_bucket
                .get(18..)
                .map_or_else(String::new, |tail| {
                    // The name is NUL-terminated; take the bytes before the first NUL
                    // (or the whole tail when unterminated) without slice indexing.
                    let end = tail
                        .iter()
                        .position(|byte| *byte == 0)
                        .unwrap_or(tail.len());
                    let name = tail.get(..end).unwrap_or(tail);
                    String::from_utf8_lossy(name).into_owned()
                });
            Some(GroupNoticeItem {
                asset_type,
                item_name,
            })
        } else {
            None
        };
        Some(GroupNoticeReceived {
            group_id,
            sender_name: self.from_agent_name.clone(),
            subject,
            body,
            timestamp: self.timestamp,
            attachment,
        })
    }

    /// Decodes a received **group-membership invitation**
    /// ([`ImDialog::GroupInvitation`]) — the "join this group?" offer — into the
    /// pieces a viewer displays and the ids it echoes back when accepting or
    /// declining ([`GroupInvitationReceived`]).
    ///
    /// The reference `invite_bucket_t` [`binary_bucket`](Self::binary_bucket) is
    /// 20 bytes:
    ///
    /// ```text
    /// [0..4]   membership fee (S32, network / big-endian order)
    /// [4..20]  the role id the invitee would be enrolled under (16 bytes)
    /// ```
    ///
    /// OpenSim sends the bucket all-zeroed (a free join into the Everyone role);
    /// Second Life fills in the fee and role. A bucket of the wrong length yields
    /// a zero fee and nil role (the invitation is still actionable — the fee and
    /// role are the simulator's to enforce on accept). The **group id** is the
    /// invitation IM's [`from_agent_id`](Self::from_agent_id) (the simulator sets
    /// a group invitation's sender to the group), the **transaction id** its
    /// [`id`](Self::id) (echoed back on the reply), and the **inviter name** its
    /// [`from_agent_name`](Self::from_agent_name). Returns `None` for any other
    /// dialog.
    #[must_use]
    #[expect(
        clippy::big_endian_bytes,
        reason = "a group invitation's membership fee is a wire-defined big-endian S32"
    )]
    pub fn group_invitation(&self) -> Option<GroupInvitationReceived> {
        if !matches!(self.dialog, ImDialog::GroupInvitation) {
            return None;
        }
        // The fee is a big-endian S32 in the first four bucket bytes; a
        // wrong-sized bucket (e.g. OpenSim's zeroed 20 bytes still fits) reads as
        // zero rather than failing the whole decode.
        let membership_fee = self
            .binary_bucket
            .get(0..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map_or(0, i32::from_be_bytes);
        // The role id follows the fee (bytes 4..20); a truncated bucket leaves it
        // nil (the Everyone role).
        let role_id = self
            .binary_bucket
            .get(4..20)
            .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
            .map_or_else(
                || GroupRoleKey::from(Uuid::nil()),
                |bytes| GroupRoleKey::from(Uuid::from_bytes(bytes)),
            );
        Some(GroupInvitationReceived {
            group_id: GroupKey::from(self.from_agent_id.uuid()),
            role_id,
            membership_fee,
            transaction_id: self.id,
            inviter_name: self.from_agent_name.clone(),
            message: self.message.clone(),
        })
    }

    /// Whether an answer to this offer goes over the offline answer
    /// capabilities (`AcceptFriendship` / `DeclineFriendship`,
    /// `AcceptGroupInvite` / `DeclineGroupInvite`) where the region grants
    /// them — the `use_offline_cap` of [`Command::AcceptFriendship`](crate::Command::AcceptFriendship)
    /// and its kin. The reference's rule: any friendship offer that was kept
    /// while the agent was away (`friendship_offer_callback`), and a kept
    /// invitation without a transaction id to echo over UDP, which is how
    /// `ReadOfflineMsgs` hands one over (`LLIMProcessing::processNewMessage`).
    #[must_use]
    pub const fn answered_over_capabilities(&self) -> bool {
        match self.dialog {
            ImDialog::FriendshipOffered => self.offline,
            ImDialog::GroupInvitation => self.offline && self.id.is_nil(),
            _ => false,
        }
    }
}

/// A received group notice, decoded from an [`ImDialog::GroupNotice`]
/// [`InstantMessage`] by [`InstantMessage::group_notice`]. The subject / body are
/// split from the IM message; the group id and attachment come from the binary
/// bucket.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupNoticeReceived {
    /// The group the notice was posted to.
    pub group_id: GroupKey,
    /// The name of the member who posted the notice.
    pub sender_name: String,
    /// The notice subject (the part before the first `|` of the message).
    pub subject: String,
    /// The notice body (everything after the first `|`; empty when absent).
    pub body: String,
    /// The notice's timestamp as a Unix time in seconds, or `None` when unset.
    pub timestamp: Option<u32>,
    /// The attached inventory item, if the notice carries one.
    pub attachment: Option<GroupNoticeItem>,
}

impl GroupNoticeReceived {
    /// The [`ImDialog::GroupNotice`] instant message that delivers this notice
    /// to `to` under the notice id `notice` — what a simulator sends a member
    /// when the notice is posted, and the inverse of
    /// [`InstantMessage::group_notice`]: `subject|body` as the message, the
    /// reference `notice_bucket_full_t` as the bucket, and the group as the
    /// sender, as OpenSim sends it.
    ///
    /// # Errors
    ///
    /// [`sl_wire::WireError::ValueOutOfRange`] for an attachment whose asset
    /// type has no one-byte code.
    pub fn instant_message(
        &self,
        notice: Uuid,
        to: AgentKey,
    ) -> Result<InstantMessage, sl_wire::WireError> {
        let (has_inventory, asset_type, item_name) = match &self.attachment {
            Some(item) => {
                let code = item.asset_type.to_code();
                let code =
                    u8::try_from(code).map_err(|_err| sl_wire::WireError::ValueOutOfRange {
                        field: "group_notice_asset_type".into(),
                        value: i64::from(code),
                    })?;
                (1, code, item.item_name.as_bytes())
            }
            None => (0, 0, &[][..]),
        };
        let mut bucket = Vec::with_capacity(19_usize.saturating_add(item_name.len()));
        bucket.push(has_inventory);
        bucket.push(asset_type);
        bucket.extend_from_slice(self.group_id.uuid().as_bytes());
        bucket.extend_from_slice(item_name);
        bucket.push(0);
        Ok(InstantMessage {
            from_agent_id: AgentKey::from(self.group_id.uuid()),
            from_agent_name: self.sender_name.clone(),
            to_agent_id: to,
            dialog: ImDialog::GroupNotice,
            from_group: true,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: self.timestamp,
            id: notice,
            parent_estate_id: 0,
            message: format!("{}|{}", self.subject, self.body),
            binary_bucket: bucket,
        })
    }
}

/// A received group-membership invitation, decoded from an
/// [`ImDialog::GroupInvitation`] [`InstantMessage`] by
/// [`InstantMessage::group_invitation`]. Reply by echoing
/// [`group_id`](Self::group_id) and [`transaction_id`](Self::transaction_id)
/// back in an `IM_GROUP_INVITATION_ACCEPT` / `IM_GROUP_INVITATION_DECLINE` IM
/// (the reference `send_join_group_response`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupInvitationReceived {
    /// The group the invitee is invited to join (the invitation IM's sender).
    pub group_id: GroupKey,
    /// The role the invitee would be enrolled under (nil = the Everyone role);
    /// the simulator enforces it on accept from the stored invite, so the reply
    /// need not carry it.
    pub role_id: GroupRoleKey,
    /// The one-off L$ fee to join (0 = free); the simulator charges it on accept.
    pub membership_fee: i32,
    /// The invitation's transaction id (the IM's `id`), echoed back on the reply
    /// so the simulator can match it to the pending invite.
    pub transaction_id: Uuid,
    /// The name of the agent who sent the invitation.
    pub inviter_name: String,
    /// The human-readable invitation message the simulator composed.
    pub message: String,
}

/// The inventory item attached to a received group notice — its class and name,
/// for display. Accepting the item (copying it into inventory) is the viewer's
/// notice-attachment accept path, not this decode.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupNoticeItem {
    /// The attached item's asset class.
    pub asset_type: AssetType,
    /// The attached item's display name.
    pub item_name: String,
}

/// The next `|`-separated field of a teleport offer's binary bucket, as a
/// number.
fn bucket_number<'a, T: core::str::FromStr>(
    fields: &mut impl Iterator<Item = &'a str>,
) -> Option<T> {
    fields.next()?.trim().parse().ok()
}

/// Where a teleport offer leads, as Second Life states it in the offer's binary
/// bucket (see [`InstantMessage::lure_destination`]).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LureDestination {
    /// The destination region.
    pub region_handle: RegionHandle,
    /// Where in it the accepter lands, to the metre.
    pub position: RegionCoordinates,
    /// Which way the accepter is to face, each component a whole number.
    pub look_at: Vector,
    /// The destination region's rating; [`Maturity::Unknown`] when the offer
    /// does not state one.
    pub maturity: Maturity,
}

/// An inventory offer received over IM, decoded from the binary bucket of an
/// [`ImDialog::InventoryOffered`] / [`ImDialog::TaskInventoryOffered`]
/// [`InstantMessage`] (see [`InstantMessage::inventory_offer`]). Reply with
/// [`Session::accept_inventory_offer`](crate::Session::accept_inventory_offer)
/// or [`Session::decline_inventory_offer`](crate::Session::decline_inventory_offer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InventoryOffer {
    /// The offered asset's class ([`AssetType::Folder`] for a whole folder).
    pub asset_type: AssetType,
    /// The offered item's id, or — for a folder offer ([`AssetType::Folder`]) —
    /// the offered folder's id, typed accordingly; `None` for an object's offer,
    /// which names no id (its bucket is the asset type alone).
    pub item_id: Option<InventoryItemOrFolderKey>,
    /// The offer's transaction id (the IM's `id`), echoed back when replying.
    pub transaction_id: Uuid,
    /// The agent (or, for a task offer, the object owner) that made the offer.
    pub from_agent_id: AgentKey,
    /// Whether the offer came from an in-world object/task rather than an agent.
    pub from_task: bool,
}

impl InventoryOffer {
    /// The binary bucket of the instant message that makes this offer —
    /// `[asset-type byte] ++ [16-byte id]` for an agent's, the asset-type byte
    /// alone for an object's that names no id — the inverse of
    /// [`InstantMessage::inventory_offer`].
    ///
    /// # Errors
    ///
    /// [`sl_wire::WireError::ValueOutOfRange`] for an asset type with no
    /// one-byte code.
    pub fn binary_bucket(&self) -> Result<Vec<u8>, sl_wire::WireError> {
        match self.item_id {
            Some(id) => {
                crate::session::conversions::inventory_offer_bucket(self.asset_type, id.uuid())
            }
            None => {
                crate::session::conversions::inventory_offer_bucket(self.asset_type, Uuid::nil())
                    .map(|mut bucket| {
                        bucket.truncate(1);
                        bucket
                    })
            }
        }
    }

    /// The dialog that accepts this offer: [`ImDialog::TaskInventoryAccepted`]
    /// for an object's, [`ImDialog::InventoryAccepted`] for an agent's — the
    /// offer's dialog plus one, as the reference's `sendReceiveResponse` sends.
    #[must_use]
    pub const fn accept_dialog(&self) -> ImDialog {
        if self.from_task {
            ImDialog::TaskInventoryAccepted
        } else {
            ImDialog::InventoryAccepted
        }
    }

    /// The dialog that declines this offer: [`ImDialog::TaskInventoryDeclined`]
    /// for an object's, [`ImDialog::InventoryDeclined`] for an agent's — the
    /// offer's dialog plus two.
    #[must_use]
    pub const fn decline_dialog(&self) -> ImDialog {
        if self.from_task {
            ImDialog::TaskInventoryDeclined
        } else {
            ImDialog::InventoryDeclined
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_types::key::{
        AgentKey, GroupKey, GroupRoleKey, InventoryFolderKey, InventoryKey, ObjectKey,
    };
    use sl_types::map::RegionCoordinates;
    use uuid::Uuid;

    use super::{
        AgentOrObjectKey, AssetType, ChatSource, ChatType, ChatTypeNotAVolume, ImDialog,
        InstantMessage, InventoryItemOrFolderKey,
    };

    /// A teleport offer whose binary bucket is `bucket`.
    fn lure_im(bucket: &[u8]) -> InstantMessage {
        InstantMessage {
            dialog: ImDialog::LureUser,
            from_group: false,
            binary_bucket: bucket.to_vec(),
            ..group_notice_im("Join me", Vec::new())
        }
    }

    /// The bucket aditi sent with an offer made from a General region decodes
    /// to that region, the offerer's spot, its facing and the rating — the
    /// padding space and the terminator included.
    #[test]
    fn a_second_life_lure_bucket_names_its_destination() -> Result<(), String> {
        let offer = lure_im(b"255232|256512|10|10|42|-1|0|-0|PG \0");
        let destination = offer
            .lure_destination()
            .ok_or("the measured bucket should decode")?;
        assert_eq!(
            destination,
            super::LureDestination {
                region_handle: sl_wire::RegionHandle::from_grid(997, 1002),
                position: RegionCoordinates::new(10.0, 10.0, 42.0),
                look_at: sl_types::lsl::Vector {
                    x: -1.0,
                    y: 0.0,
                    z: 0.0,
                },
                maturity: super::Maturity::Pg,
            }
        );
        assert_eq!(
            lure_im(b"255232|256512|10|10|42|-1|0|-0|A")
                .lure_destination()
                .map(|destination| destination.maturity),
            Some(super::Maturity::Adult),
            "a rating without the padding or the terminator reads the same"
        );
        Ok(())
    }

    /// OpenSim's offer carries an empty bucket, and the place is in its lure id:
    /// there is nothing to decode, and garbage is not guessed at. Neither is the
    /// bucket of a message that is no offer.
    #[test]
    fn a_bucket_that_names_no_destination_decodes_to_none() {
        assert_eq!(lure_im(b"").lure_destination(), None);
        assert_eq!(lure_im(b"\0").lure_destination(), None);
        assert_eq!(lure_im(b"255232|256512|10").lure_destination(), None);
        assert_eq!(
            lure_im(b"x|256512|10|10|42|-1|0|0|PG").lure_destination(),
            None
        );
        let request = InstantMessage {
            dialog: ImDialog::TeleportRequest,
            ..lure_im(b"255232|256512|10|10|42|-1|0|-0|PG")
        };
        assert_eq!(request.lure_destination(), None);
    }

    /// A group-notice IM with the given message and binary bucket, for the
    /// [`InstantMessage::group_notice`] tests.
    fn group_notice_im(message: &str, bucket: Vec<u8>) -> InstantMessage {
        InstantMessage {
            from_agent_id: AgentKey::from(Uuid::from_u128(0x6009)),
            from_agent_name: "Board Member".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xa12)),
            dialog: ImDialog::GroupNotice,
            from_group: true,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: Some(1_700_000_000),
            id: Uuid::from_u128(0x0117),
            parent_estate_id: 0,
            message: message.to_owned(),
            binary_bucket: bucket,
        }
    }

    /// A group id embedded in a full notice bucket header, with an optional
    /// attachment (`has_inventory`, asset type, item name).
    fn notice_bucket(group: Uuid, attachment: Option<(u8, &str)>) -> Vec<u8> {
        let mut bucket = Vec::new();
        match attachment {
            Some((asset_type, _name)) => {
                bucket.push(1);
                bucket.push(asset_type);
            }
            None => {
                bucket.push(0);
                bucket.push(0);
            }
        }
        bucket.extend_from_slice(group.as_bytes());
        if let Some((_asset_type, name)) = attachment {
            bucket.extend_from_slice(name.as_bytes());
        }
        bucket.push(0); // NUL terminator for the item name.
        bucket
    }

    /// A notice encoded into the IM a simulator sends decodes back to itself,
    /// with an attachment and without, and is the bucket the decoder's own
    /// fixtures spell out by hand.
    #[test]
    fn a_group_notice_round_trips_through_its_instant_message() -> Result<(), String> {
        let group = Uuid::from_u128(0x9401);
        let to = AgentKey::from(Uuid::from_u128(0xa12));
        for attachment in [
            None,
            Some(super::GroupNoticeItem {
                asset_type: AssetType::Notecard,
                item_name: "Agenda".to_owned(),
            }),
        ] {
            let notice = super::GroupNoticeReceived {
                group_id: GroupKey::from(group),
                sender_name: "Board Member".to_owned(),
                subject: "Board meeting".to_owned(),
                body: "Tuesday | noon SLT".to_owned(),
                timestamp: Some(1_700_000_000),
                attachment: attachment.clone(),
            };
            let im = notice
                .instant_message(Uuid::from_u128(0x0117), to)
                .map_err(|error| error.to_string())?;
            assert_eq!(im.dialog, ImDialog::GroupNotice);
            assert_eq!(im.to_agent_id, to);
            assert_eq!(im.id, Uuid::from_u128(0x0117));
            let code = attachment
                .as_ref()
                .map(|item| u8::try_from(item.asset_type.to_code()))
                .transpose()
                .map_err(|error| error.to_string())?;
            assert_eq!(
                im.binary_bucket,
                notice_bucket(
                    group,
                    attachment
                        .as_ref()
                        .zip(code)
                        .map(|(item, code)| (code, item.item_name.as_str()))
                )
            );
            assert_eq!(im.group_notice(), Some(notice));
        }
        Ok(())
    }

    /// An offer's bucket decodes back to the offer, for an item and a folder.
    #[test]
    fn an_inventory_offer_round_trips_through_its_bucket() -> Result<(), String> {
        for (asset_type, item_id) in [
            (
                AssetType::Notecard,
                InventoryItemOrFolderKey::Item(InventoryKey::from(Uuid::from_u128(0x17e))),
            ),
            (
                AssetType::Folder,
                InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(Uuid::from_u128(0xf0))),
            ),
        ] {
            let offer = super::InventoryOffer {
                asset_type,
                item_id: Some(item_id),
                transaction_id: Uuid::from_u128(0x7a),
                from_agent_id: AgentKey::from(Uuid::from_u128(0x6009)),
                from_task: false,
            };
            let im = InstantMessage {
                dialog: ImDialog::InventoryOffered,
                id: offer.transaction_id,
                from_group: false,
                binary_bucket: offer.binary_bucket().map_err(|error| error.to_string())?,
                ..group_notice_im("Agenda", Vec::new())
            };
            assert_eq!(im.inventory_offer(), Some(offer));
        }
        Ok(())
    }

    /// A group notice with no attachment decodes its group, sender, subject and
    /// body, and reports no attachment.
    #[test]
    fn group_notice_without_attachment_decodes() -> Result<(), String> {
        let group = Uuid::from_u128(0x9401);
        let im = group_notice_im(
            "Board meeting|Tuesday at noon SLT",
            notice_bucket(group, None),
        );
        let notice = im
            .group_notice()
            .ok_or_else(|| "expected a group notice".to_owned())?;
        assert_eq!(notice.group_id, GroupKey::from(group));
        assert_eq!(notice.sender_name, "Board Member");
        assert_eq!(notice.subject, "Board meeting");
        assert_eq!(notice.body, "Tuesday at noon SLT");
        assert_eq!(notice.timestamp, Some(1_700_000_000));
        assert!(notice.attachment.is_none());
        Ok(())
    }

    /// A group notice with an attachment decodes the item's asset type and name.
    #[test]
    fn group_notice_with_attachment_decodes_item() -> Result<(), String> {
        let group = Uuid::from_u128(0x9402);
        // `7` is `Notecard`.
        let im = group_notice_im(
            "Rules|See attached.",
            notice_bucket(group, Some((7, "Group Rules"))),
        );
        let notice = im
            .group_notice()
            .ok_or_else(|| "expected a group notice".to_owned())?;
        let attachment = notice
            .attachment
            .ok_or_else(|| "expected an attachment".to_owned())?;
        assert_eq!(attachment.asset_type, AssetType::Notecard);
        assert_eq!(attachment.item_name, "Group Rules");
        Ok(())
    }

    /// A body may itself contain `|`s — only the first splits subject from body.
    #[test]
    fn group_notice_body_keeps_later_pipes() -> Result<(), String> {
        let im = group_notice_im(
            "Subject|a|b|c",
            notice_bucket(Uuid::from_u128(0x9403), None),
        );
        let notice = im
            .group_notice()
            .ok_or_else(|| "expected a group notice".to_owned())?;
        assert_eq!(notice.subject, "Subject");
        assert_eq!(notice.body, "a|b|c");
        Ok(())
    }

    /// A message with no `|` is all subject, empty body.
    #[test]
    fn group_notice_without_pipe_is_all_subject() -> Result<(), String> {
        let im = group_notice_im(
            "Just a subject",
            notice_bucket(Uuid::from_u128(0x9404), None),
        );
        let notice = im
            .group_notice()
            .ok_or_else(|| "expected a group notice".to_owned())?;
        assert_eq!(notice.subject, "Just a subject");
        assert_eq!(notice.body, "");
        Ok(())
    }

    /// A truncated bucket (no room for the 18-byte header) falls back to the
    /// sender id for the group and reports no attachment.
    #[test]
    fn group_notice_truncated_bucket_falls_back_to_sender() -> Result<(), String> {
        let mut im = group_notice_im("Subject|Body", Vec::new());
        im.from_agent_id = AgentKey::from(Uuid::from_u128(0x9405));
        let notice = im
            .group_notice()
            .ok_or_else(|| "expected a group notice".to_owned())?;
        assert_eq!(notice.group_id, GroupKey::from(Uuid::from_u128(0x9405)));
        assert!(notice.attachment.is_none());
        Ok(())
    }

    /// A non-group-notice dialog yields no group notice.
    #[test]
    fn group_notice_rejects_other_dialogs() {
        let mut im = group_notice_im("Subject|Body", notice_bucket(Uuid::from_u128(0x9406), None));
        im.dialog = ImDialog::Message;
        assert!(im.group_notice().is_none());
    }

    /// A group-membership invitation IM with the given fee/role bucket and
    /// message, for the [`InstantMessage::group_invitation`] tests. The invitation
    /// IM's sender is the group and its `id` is the transaction id.
    fn group_invite_im(group: Uuid, transaction: Uuid, bucket: Vec<u8>) -> InstantMessage {
        InstantMessage {
            from_agent_id: AgentKey::from(group),
            from_agent_name: "Inviter Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xa12)),
            dialog: ImDialog::GroupInvitation,
            from_group: true,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: Some(1_700_000_000),
            id: transaction,
            parent_estate_id: 0,
            message: "Inviter Resident has invited you to join a group.".to_owned(),
            binary_bucket: bucket,
        }
    }

    /// The reference 20-byte `invite_bucket_t`: a big-endian S32 fee followed by
    /// the 16-byte role id. The fee bytes are laid out most-significant-first by
    /// hand rather than with the endian-suffixed byte methods the clippy
    /// `big_endian_bytes` restriction forbids.
    fn invite_bucket(fee: i32, role: Uuid) -> Vec<u8> {
        let mut bucket = vec![
            u8::try_from((fee >> 24) & 0xff).unwrap_or(0),
            u8::try_from((fee >> 16) & 0xff).unwrap_or(0),
            u8::try_from((fee >> 8) & 0xff).unwrap_or(0),
            u8::try_from(fee & 0xff).unwrap_or(0),
        ];
        bucket.extend_from_slice(role.as_bytes());
        bucket
    }

    /// A well-formed invitation decodes its group (the sender), transaction id
    /// (the IM id), inviter name, fee and role.
    #[test]
    fn group_invitation_decodes_fee_and_role() -> Result<(), String> {
        let group = Uuid::from_u128(0x9501);
        let role = Uuid::from_u128(0x9502);
        let transaction = Uuid::from_u128(0x9503);
        let im = group_invite_im(group, transaction, invite_bucket(150, role));
        let invite = im
            .group_invitation()
            .ok_or_else(|| "expected a group invitation".to_owned())?;
        assert_eq!(invite.group_id, GroupKey::from(group));
        assert_eq!(invite.role_id, GroupRoleKey::from(role));
        assert_eq!(invite.membership_fee, 150);
        assert_eq!(invite.transaction_id, transaction);
        assert_eq!(invite.inviter_name, "Inviter Resident");
        Ok(())
    }

    /// OpenSim sends the bucket all-zeroed (a free join into the Everyone role);
    /// that decodes to a zero fee and nil role, still actionable.
    #[test]
    fn group_invitation_zeroed_bucket_is_free_everyone() -> Result<(), String> {
        let im = group_invite_im(
            Uuid::from_u128(0x9504),
            Uuid::from_u128(0x9505),
            vec![0_u8; 20],
        );
        let invite = im
            .group_invitation()
            .ok_or_else(|| "expected a group invitation".to_owned())?;
        assert_eq!(invite.membership_fee, 0);
        assert_eq!(invite.role_id, GroupRoleKey::from(Uuid::nil()));
        Ok(())
    }

    /// A truncated bucket does not fail the decode: the fee reads as zero and the
    /// role as nil (the fee and role are the simulator's to enforce on accept).
    #[test]
    fn group_invitation_truncated_bucket_defaults() -> Result<(), String> {
        let im = group_invite_im(Uuid::from_u128(0x9506), Uuid::from_u128(0x9507), Vec::new());
        let invite = im
            .group_invitation()
            .ok_or_else(|| "expected a group invitation".to_owned())?;
        assert_eq!(invite.membership_fee, 0);
        assert_eq!(invite.role_id, GroupRoleKey::from(Uuid::nil()));
        Ok(())
    }

    /// A non-invitation dialog yields no group invitation.
    #[test]
    fn group_invitation_rejects_other_dialogs() {
        let mut im = group_invite_im(
            Uuid::from_u128(0x9508),
            Uuid::from_u128(0x9509),
            invite_bucket(0, Uuid::nil()),
        );
        im.dialog = ImDialog::Message;
        assert!(im.group_invitation().is_none());
    }

    /// A kept friendship offer is answered over the capabilities whatever its
    /// id; a kept invitation only when it has no id to echo over UDP; a live
    /// one never.
    #[test]
    fn kept_offers_are_answered_over_the_capabilities() {
        let mut im = group_invite_im(Uuid::from_u128(0x950a), Uuid::nil(), Vec::new());
        assert!(!im.answered_over_capabilities());
        im.offline = true;
        assert!(im.answered_over_capabilities());
        im.id = Uuid::from_u128(0x950b);
        assert!(!im.answered_over_capabilities());
        im.dialog = ImDialog::FriendshipOffered;
        assert!(im.answered_over_capabilities());
        im.offline = false;
        assert!(!im.answered_over_capabilities());
    }

    /// An [`AgentKey`] is a transparent wrapper over its [`Uuid`]: wrapping a raw
    /// id and unwrapping it again yields the identical bytes, so the on-wire
    /// representation is unchanged by the newtype.
    #[test]
    fn agent_key_round_trips_uuid_bit_identically() {
        for raw in [
            Uuid::nil(),
            Uuid::from_u128(1),
            Uuid::from_u128(0xdead_beef_dead_beef_dead_beef_dead_beef),
        ] {
            assert_eq!(AgentKey::from(raw).uuid(), raw);
        }
    }

    /// The sender id carried on an [`InstantMessage`] survives the inventory-offer
    /// extraction path unchanged — the `from_agent_id` typed as [`AgentKey`] is
    /// copied through to the [`InventoryOffer`] with byte-identical contents.
    #[test]
    fn instant_message_from_agent_id_survives_inventory_offer() -> Result<(), String> {
        let sender = Uuid::from_u128(0xa11);
        let item = Uuid::from_u128(0xbb22);
        // The bucket is `[asset-type byte] ++ [16-byte item id]`; 7 is `Notecard`.
        let mut bucket = vec![7_u8];
        bucket.extend_from_slice(item.as_bytes());
        let im = InstantMessage {
            from_agent_id: AgentKey::from(sender),
            from_agent_name: "Giver Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xa12)),
            dialog: ImDialog::InventoryOffered,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0xcc33),
            parent_estate_id: 0,
            message: "here you go".to_owned(),
            binary_bucket: bucket,
        };
        let offer = im
            .inventory_offer()
            .ok_or_else(|| "expected a valid inventory offer".to_owned())?;
        assert_eq!(offer.from_agent_id, im.from_agent_id);
        assert_eq!(offer.from_agent_id.uuid(), sender);
        // The bucket leads with `7` (`Notecard`), so the id is typed as an item.
        assert_eq!(
            offer.item_id,
            Some(InventoryItemOrFolderKey::Item(InventoryKey::from(item)))
        );
        assert_eq!(offer.asset_type, AssetType::Notecard);
        Ok(())
    }

    /// A whole-folder offer leads its bucket with [`AssetType::Folder`], so the
    /// id is typed as a folder rather than an item.
    #[test]
    fn folder_inventory_offer_types_id_as_folder() -> Result<(), String> {
        let folder = Uuid::from_u128(0x00F0_1DE2);
        // `8` is `AssetType::Folder`.
        let mut bucket = vec![8_u8];
        bucket.extend_from_slice(folder.as_bytes());
        let im = InstantMessage {
            from_agent_id: AgentKey::from(Uuid::from_u128(0xa11)),
            from_agent_name: "Giver Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xa12)),
            dialog: ImDialog::InventoryOffered,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(0xcc33),
            parent_estate_id: 0,
            message: "a whole folder".to_owned(),
            binary_bucket: bucket,
        };
        let offer = im
            .inventory_offer()
            .ok_or_else(|| "expected a valid inventory offer".to_owned())?;
        assert_eq!(offer.asset_type, AssetType::Folder);
        assert_eq!(
            offer.item_id,
            Some(InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(
                folder
            )))
        );
        Ok(())
    }

    /// A [`ChatSource`] round-trips through the wire `(SourceType, SourceID)`
    /// pair: each kind decodes from its byte and id, then re-emits them
    /// unchanged.
    #[test]
    fn chat_source_round_trips_wire_pair() {
        let agent = Uuid::from_u128(0x000A_9E47);
        let object = Uuid::from_u128(0x000B_7EC7);
        for (source_type, source_id, expected) in [
            (0_u8, Uuid::nil(), ChatSource::System),
            (1, agent, ChatSource::Agent(AgentKey::from(agent))),
            (2, object, ChatSource::Object(ObjectKey::from(object))),
            (
                9,
                object,
                ChatSource::Unknown {
                    source_type: 9,
                    source_id: object,
                },
            ),
        ] {
            let source = ChatSource::from_wire(source_type, source_id);
            assert_eq!(source, expected);
            assert_eq!(source.source_type_byte(), source_type);
            assert_eq!(source.source_id(), source_id);
        }
        // The recognised kinds project to an `AgentOrObjectKey`; the rest do not.
        assert_eq!(
            ChatSource::Agent(AgentKey::from(agent)).agent_or_object(),
            Some(AgentOrObjectKey::Agent(AgentKey::from(agent)))
        );
        assert_eq!(ChatSource::System.agent_or_object(), None);
    }

    /// Every [`sl_types::chat::ChatVolume`] widens to a [`ChatType`] and narrows
    /// back to the identical volume — the conversion is a lossless round trip
    /// for all four volume variants.
    #[test]
    fn chat_volume_round_trips_through_chat_type() -> Result<(), ChatTypeNotAVolume> {
        for volume in [
            sl_types::chat::ChatVolume::Whisper,
            sl_types::chat::ChatVolume::Say,
            sl_types::chat::ChatVolume::Shout,
            sl_types::chat::ChatVolume::RegionSay,
        ] {
            let chat_type = ChatType::from(volume);
            assert_eq!(sl_types::chat::ChatVolume::try_from(chat_type)?, volume);
        }
        Ok(())
    }

    /// The non-volume chat types (typing triggers, debug channel, owner, direct,
    /// and unknown bytes) have no [`sl_types::chat::ChatVolume`] equivalent and
    /// narrow to a [`ChatTypeNotAVolume`] error.
    #[test]
    fn non_volume_chat_types_have_no_volume() {
        for chat_type in [
            ChatType::StartTyping,
            ChatType::StopTyping,
            ChatType::DebugChannel,
            ChatType::Owner,
            ChatType::Direct,
            ChatType::Unknown(42),
        ] {
            assert_eq!(
                sl_types::chat::ChatVolume::try_from(chat_type),
                Err(ChatTypeNotAVolume { chat_type })
            );
        }
    }
}
