//! Wire/LLSD <-> value-type converters shared by the session impls, plus the
//! server-side CAPS serializers and their round-trip tests.

use super::chat_session::{
    ChatSessionAgentUpdate, ChatSessionKind, InviteChannel, ServerHistoryMessage,
    SessionTransition, VoiceChannelInfo,
};
use crate::GroupRoleKey;
use crate::appearance;
use crate::bookkeeping_ids::ImSessionId;
use crate::types::{
    AccountBenefits, ActiveGroup, AlertInfo, AssetType, AvatarAppearance, AvatarAttachment,
    AvatarGroupMembership, AvatarInterests, AvatarName, AvatarPickerResult, AvatarProperties,
    ChatAudible, ChatMessage, ChatSource, ChatType, ClassifiedCategory, ClassifiedInfo,
    CloudPosDensity, Color, ColorAlpha, DayCycle, DayCycleFrame, DayNames, DensityLayer,
    DirLandResult, DisplayNameUpdate, EconomyData, EnvironmentAsset, EnvironmentSettings,
    EnvironmentUpdate, EstateAccessKind, EstateInfo, Event, Friend, FriendRights, Glow,
    GroupAccountDetails, GroupAccountDetailsEntry, GroupAccountSummary, GroupAccountTransaction,
    GroupAccountTransactions, GroupActiveProposalItem, GroupBan, GroupBanAction, GroupMember,
    GroupMembership, GroupName, GroupNotice, GroupNoticeKey, GroupProfile, GroupRole, GroupTitle,
    GroupVote, GroupVoteHistoryItem, ImDialog, InstantMessage, InventoryFolder, InventoryItem,
    InventoryListing, InventoryType, LandProduct, LandStatExtended, LandStatItem,
    LandStatReportType, LandStatScore, LandingType, MapBlockBatch, MapBlockRecord, MapItem,
    MapItemType, MapLayer, MapRegionInfo, MapRequestFlags, Maturity, MoneyBalance,
    MoneyTransaction, MuteEntry, MuteFlags, MuteType, NavMeshBuildStatus, NavMeshStatus,
    NeighborInfo, Object, ObjectProperties, ObjectTransform, OpenRegionInfo, ParcelCategory,
    ParcelInfo, ParcelLlsdDialect, ParcelMediaData, ParcelMediaSharing, ParcelObjectOwner,
    ParcelRequestResult, ParcelStatus, PickInfo, PickKey, PlacesResult, PlayingAnimation,
    PrimShapeParams, ProductType, ProposalCandidateId, ProposalVoteId, RegionChatSettings,
    RegionCombatSettings, RegionIdentity, RegionLimits, RegionTerrainComposition,
    RequiredVoiceVersion, RestoreItem, SaleType, Scale, ScriptDialog, ScriptPermissionRequest,
    ScriptPermissions, SetDisplayNameReply, SkySettings, TRACK_MAX, TaskInventoryItem,
    WaterSettings, avatar_texture,
};
use sl_types::chat::ChatChannel;
use sl_types::key::AgentKey;
use sl_types::key::ClassifiedKey;
use sl_types::key::ExperienceKey;
use sl_types::key::FriendKey;
use sl_types::key::GroupKey;
use sl_types::key::InventoryFolderKey;
use sl_types::key::InventoryKey;
use sl_types::key::ObjectKey;
use sl_types::key::ParcelKey;
use sl_types::key::TextureKey;
use sl_types::lsl::{Rotation, Vector};
use sl_types::map::GridCoordinates;
use sl_types::map::GridRectangle;
use sl_types::map::GridRectangleLike as _;
use sl_types::map::RegionCoordinates;
use sl_wire::DisplayName;
use sl_wire::FakeParcelId;
use sl_wire::messages::{
    AgentDataUpdateAgentDataBlock, AgentGroupDataUpdateGroupDataBlock,
    AvatarGroupsReplyGroupDataBlock, AvatarInterestsReplyPropertiesDataBlock,
    AvatarPropertiesReplyPropertiesDataBlock, BulkUpdateInventoryFolderDataBlock,
    BulkUpdateInventoryItemDataBlock, ChatFromSimulatorChatDataBlock, ClassifiedInfoReplyDataBlock,
    EnableSimulatorSimulatorInfoBlock, EstateOwnerMessageParamListBlock,
    FetchInventoryReplyInventoryDataBlock, GroupAccountDetailsReply, GroupAccountSummaryReply,
    GroupAccountTransactionsReply, GroupActiveProposalItemReplyProposalDataBlock,
    GroupMembersReplyMemberDataBlock, GroupNoticesListReplyDataBlock,
    GroupProfileReplyGroupDataBlock, GroupRoleDataReplyRoleDataBlock,
    GroupTitlesReplyGroupDataBlock, GroupVoteHistoryItemReply,
    ImprovedInstantMessageAgentDataBlock, ImprovedInstantMessageMessageBlockBlock,
    InventoryDescendentsFolderDataBlock, InventoryDescendentsItemDataBlock, MapBlockReply,
    MapBlockReplyAgentDataBlock, MapBlockReplyDataBlock, MapBlockReplySizeBlock, MapItemReply,
    MapItemReplyAgentDataBlock, MapItemReplyDataBlock, MapItemReplyRequestDataBlock, MapLayerReply,
    MapLayerReplyAgentDataBlock, MapLayerReplyLayerDataBlock, ObjectPropertiesObjectDataBlock,
    ObjectShapeObjectDataBlock, ObjectUpdateObjectDataBlock, ParcelProperties,
    PickInfoReplyDataBlock, UUIDGroupNameReply, UUIDNameReply,
    UpdateCreateInventoryItemInventoryDataBlock,
};
use sl_wire::{Direction, GlobalCoordinates};
use sl_wire::{Llsd, LlsdEncoding, SkeletonFolder, parse_llsd_serialized, to_llsd_serialized};
use sl_wire::{Permissions, Permissions5};
use sl_wire::{RegionFlags, RegionHandle};

use crate::asset_keys::AssetKey;
use sl_types::money::LindenAmount;
use sl_wire::{RegionLocalObjectId, RegionLocalParcelId};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use uuid::Uuid;

/// Decodes name/SKU bytes to a `String`, dropping any trailing NUL padding the
/// simulator appends to fixed-width string fields.
pub(crate) fn trimmed_string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .to_owned()
}

/// Decodes a region handle's grid coordinates (region index pair) into the typed
/// [`GridCoordinates`]. A real grid index always fits the `u16` the type holds;
/// the only way [`GridCoordinates::try_from`] can fail is a malformed handle, in
/// which case we fall back to the `(0, 0)` "unknown" sentinel.
pub(crate) fn grid_coordinates_from_handle(handle: RegionHandle) -> GridCoordinates {
    GridCoordinates::from(handle)
}

/// Parses a UUID from a wire string field that carries a UUID in text form
/// (e.g. the `Creator` of an `EventInfoReply`), dropping any trailing NUL
/// padding. A present-but-unparsable value is a hard
/// [`WireError::InvalidUuid`] rather than the silently-coerced nil UUID the
/// viewer's `LLUUID(buffer)` would produce.
pub(crate) fn parse_uuid_string(
    field: &'static str,
    bytes: &[u8],
) -> Result<Uuid, sl_wire::WireError> {
    parse_uuid_field(field, trimmed_string(bytes).trim())
}

/// Converts a wire array index that uses a negative value to mean "absent"
/// (e.g. the `You`/`Prey` fields of `CoarseLocationUpdate`) into an
/// `Option<usize>`: negative values become `None`.
pub(crate) fn index_into(index: i16) -> Option<usize> {
    usize::try_from(index).ok()
}

/// Encodes a string as NUL-terminated UTF-8 bytes, as the viewer sends variable
/// string fields on the wire.
pub(crate) fn with_nul(s: &str) -> Vec<u8> {
    let mut bytes = s.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

/// Builds an inventory-offer binary bucket: the asset-type byte followed by the
/// item's (or folder's) 16 raw id bytes, as the viewer's give-inventory path
/// packs it (#28). An asset type whose code does not fit the single wire byte is
/// a hard [`WireError::ValueOutOfRange`] rather than a silently-written `0`
/// (which would mistag the offer as a texture).
pub(crate) fn inventory_offer_bucket(
    asset_type: AssetType,
    id: Uuid,
) -> Result<Vec<u8>, sl_wire::WireError> {
    let code =
        u8::try_from(asset_type.to_code()).map_err(|_err| sl_wire::WireError::ValueOutOfRange {
            field: "inventory_offer_asset_type".into(),
            value: i64::from(asset_type.to_code()),
        })?;
    let mut bucket = Vec::with_capacity(17);
    bucket.push(code);
    bucket.extend_from_slice(id.as_bytes());
    Ok(bucket)
}

/// Concatenates the raw 16-byte ids of `uuids` (the conference-start invitee
/// bucket form, #28).
pub(crate) fn pack_uuids(uuids: &[Uuid]) -> Vec<u8> {
    let mut packed = Vec::with_capacity(uuids.len().saturating_mul(16));
    for id in uuids {
        packed.extend_from_slice(id.as_bytes());
    }
    packed
}

/// Splits a conference-start invitee bucket back into its packed 16-byte ids —
/// the inverse of [`pack_uuids`], used by the simulator side to decode a
/// client's `SessionConferenceStart`. A trailing partial chunk is ignored.
pub(crate) fn unpack_uuids(bucket: &[u8]) -> Vec<Uuid> {
    bucket
        .as_chunks::<16>()
        .0
        .iter()
        .map(|chunk| Uuid::from_bytes(*chunk))
        .collect()
}

/// Extracts the region handle encoded in a teleport lure id, when the id is one
/// of OpenSim's *fake parcel ids* ([`FakeParcelId`], `BuildFakeParcelID`).
///
/// Returns `None` for an id that does not have that layout — a Second Life lure
/// id is an opaque UUID, and its first eight bytes are **not** a region handle —
/// in which case the destination is learned from `TeleportFinish` instead.
pub(crate) fn parse_lure_region_handle(lure_id: Uuid) -> Option<RegionHandle> {
    FakeParcelId::parse(lure_id).map(|place| place.region_handle)
}

#[cfg(test)]
mod lure_region_handle_tests {
    use pretty_assertions::assert_eq;
    use sl_wire::{FakeParcelId, RegionHandle};
    use uuid::Uuid;

    use super::parse_lure_region_handle;

    #[test]
    fn an_opensim_fake_parcel_lure_id_yields_its_region() {
        let handle = RegionHandle::from_grid(1000, 1001);
        let lure_id = FakeParcelId {
            region_handle: handle,
            x: 128,
            y: 64,
            z: 23,
        }
        .to_uuid();
        assert_eq!(parse_lure_region_handle(lure_id), Some(handle));
    }

    #[test]
    fn an_opaque_second_life_lure_id_yields_no_handle() {
        // A real (random) UUID: its first eight bytes are not a region handle,
        // and reading them as one is what used to fabricate a destination.
        let lure_id = Uuid::from_u128(0x3b6b_7c62_8f8f_4e34_9c1a_79c2_e2ba_0fd1);
        assert_eq!(parse_lure_region_handle(lure_id), None);
        assert_eq!(parse_lure_region_handle(Uuid::nil()), None);
    }
}

/// A fully-specified outgoing `ImprovedInstantMessage`, the argument of
/// [`send_im`](Circuit::send_im). Groups the dialog-dependent fields so the
/// offer-reply / give-inventory / conference flows (#28) share one builder.
pub(crate) struct OutgoingIm<'a> {
    /// The `ToAgentID` wire field. Its meaning is dialog-dependent: an agent id
    /// for a 1:1 IM, a group id for a group notice / group-session message, or
    /// an ad-hoc session id for a conference message — so it is a raw `Uuid`
    /// rather than any one typed key.
    pub(crate) to_agent_id: Uuid,
    /// Whether the message is from a group (sets the `FromGroup` flag).
    pub(crate) from_group: bool,
    /// The IM dialog (sub-type).
    pub(crate) dialog: ImDialog,
    /// The dialog-dependent id (session id, transaction id, or lure id).
    pub(crate) id: Uuid,
    /// The message text (encoded NUL-terminated).
    pub(crate) message: &'a str,
    /// The sender's display name (encoded NUL-terminated).
    pub(crate) from_name: &'a str,
    /// The dialog-dependent binary payload (e.g. a destination folder id, an
    /// offered asset's type+id, or a conference's invitee ids).
    pub(crate) binary_bucket: Vec<u8>,
}

/// Parses a downloaded mute-list file into [`MuteEntry`] values. Each non-empty
/// line is `<type> <uuid> <name>|<flags>` (the viewer's on-disk format).
pub(crate) fn parse_mute_list(bytes: &[u8]) -> Result<Vec<MuteEntry>, sl_wire::WireError> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| parse_mute_line(line).transpose())
        .collect()
}

/// Parses one mute-list line: `Ok(None)` for a blank line, `Ok(Some(_))` for a
/// well-formed entry, and a hard [`WireError`] for a present-but-malformed line
/// (a non-numeric type/flags or an unparsable UUID) — rather than silently
/// coercing the type/flags to `0` or the id to the nil UUID (which would mute
/// nobody, or the wrong avatar).
pub(crate) fn parse_mute_line(line: &str) -> Result<Option<MuteEntry>, sl_wire::WireError> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    // The flags follow the last '|'; everything before is "<type> <uuid> <name>".
    // A line with no flags suffix carries no flags (the viewer omits it), and
    // neither does one whose suffix is empty: Second Life writes a by-name
    // entry as `0 <nil> <name>|` (measured on aditi, gridspec-mute-list), and
    // the reference's `" %d %254s %254[^|]| %u"` leaves its flags at 0.
    let (head, flags) = match line.rsplit_once('|') {
        Some((head, tail)) if tail.trim().is_empty() => (head, 0),
        Some((head, tail)) => (head, parse_u32_field("mute_flags", tail)?),
        None => (line, 0),
    };
    let mut parts = head.splitn(3, ' ');
    let type_text = parts.next().unwrap_or("").trim();
    let mute_type = type_text
        .parse::<i32>()
        .map_err(|_err| sl_wire::WireError::InvalidScalar {
            field: "mute_type".into(),
            value: type_text.to_owned(),
        })?;
    let id = parse_uuid_field("mute_id", parts.next().unwrap_or("").trim())?;
    let name = parts.next().unwrap_or("").trim().to_owned();
    Ok(Some(MuteEntry {
        id,
        name,
        mute_type: MuteType::from_i32(mute_type),
        flags: MuteFlags(flags),
    }))
}

/// Parses a downloaded task-inventory `Xfer` listing — LL's plain-text
/// `inv_item { … }` format, as written by OpenSim's
/// `SceneObjectPartInventory.RequestInventoryFile` — into [`TaskInventoryItem`]
/// values. The leading `inv_object` folder section (the virtual "Contents"
/// folder) and any other non-item block are skipped; only leaf `inv_item`
/// blocks are returned. A present-but-malformed field (an unparsable id, mask,
/// or integer) or a missing required field is a hard [`WireError`](sl_wire::WireError), rather than
/// silently coercing it.
///
/// # Errors
///
/// Returns a [`sl_wire::WireError`] naming the field that is missing or does
/// not parse.
pub fn parse_task_inventory(bytes: &[u8]) -> Result<Vec<TaskInventoryItem>, sl_wire::WireError> {
    let text = String::from_utf8_lossy(bytes);
    let mut items = Vec::new();
    let mut current: Option<TaskItemFields> = None;
    // Brace depth, so an item's own closing `}` (and not those of its nested
    // `permissions`/`sale_info` blocks) ends the item.
    let mut depth: i32 = 0;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line == "{" {
            depth = depth.saturating_add(1);
            continue;
        }
        if line == "}" {
            depth = depth.saturating_sub(1);
            if current
                .as_ref()
                .is_some_and(|fields| depth <= fields.open_depth)
                && let Some(fields) = current.take()
            {
                items.push(fields.build()?);
            }
            continue;
        }
        // A "key<TAB>value" line, or a section header like "permissions 0".
        let key = line.split_whitespace().next().unwrap_or("");
        if key == "inv_item" {
            current = Some(TaskItemFields::new(depth));
            continue;
        }
        // Fields only matter inside an item: the leading `inv_object` folder
        // block has `current == None`, so its overlapping keys are ignored.
        if let Some(fields) = current.as_mut() {
            let value = line.get(key.len()..).unwrap_or("").trim();
            fields.set(key, value);
        }
    }
    Ok(items)
}

/// The raw text fields collected while scanning one `inv_item` block, resolved
/// into a [`TaskInventoryItem`] by [`build`](TaskItemFields::build).
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct TaskItemFields {
    /// The brace depth the `inv_item` opened at, so its matching close is found.
    open_depth: i32,
    /// The `item_id` line (a UUID).
    item_id: Option<String>,
    /// The `parent_id` line (the prim's UUID).
    parent_id: Option<String>,
    /// The `base_mask` permission line (hex).
    base_mask: Option<String>,
    /// The `owner_mask` permission line (hex).
    owner_mask: Option<String>,
    /// The `group_mask` permission line (hex).
    group_mask: Option<String>,
    /// The `everyone_mask` permission line (hex).
    everyone_mask: Option<String>,
    /// The `next_owner_mask` permission line (hex).
    next_owner_mask: Option<String>,
    /// The `creator_id` line (a UUID).
    creator_id: Option<String>,
    /// The `last_owner_id` line (a UUID).
    last_owner_id: Option<String>,
    /// The `group_id` line (a UUID).
    group_id: Option<String>,
    /// The `owner_id` line (a UUID).
    owner_id: Option<String>,
    /// The `group_owned` line (`0`/`1`).
    group_owned: Option<String>,
    /// The `asset_id` line (a UUID; nil when redacted).
    asset_id: Option<String>,
    /// The `type` line (an asset-type name).
    asset_type: Option<String>,
    /// The `inv_type` line (an inventory-type name).
    inv_type: Option<String>,
    /// The `flags` line (hex).
    flags: Option<String>,
    /// The `sale_type` line (a sale-type name).
    sale_type: Option<String>,
    /// The `sale_price` line (an integer).
    sale_price: Option<String>,
    /// The `name` line (terminator stripped).
    name: Option<String>,
    /// The `desc` line (terminator stripped).
    desc: Option<String>,
    /// The `creation_date` line (an integer).
    creation_date: Option<String>,
}

impl TaskItemFields {
    /// Starts a fresh item collected at brace depth `open_depth`.
    fn new(open_depth: i32) -> Self {
        Self {
            open_depth,
            ..Self::default()
        }
    }

    /// Records one `key value` line; unknown keys (and section headers) are
    /// ignored. The `name`/`desc` values have their trailing `|` terminator
    /// stripped.
    fn set(&mut self, key: &str, value: &str) {
        let owned = || value.to_owned();
        match key {
            "item_id" => self.item_id = Some(owned()),
            "parent_id" => self.parent_id = Some(owned()),
            "base_mask" => self.base_mask = Some(owned()),
            "owner_mask" => self.owner_mask = Some(owned()),
            "group_mask" => self.group_mask = Some(owned()),
            "everyone_mask" => self.everyone_mask = Some(owned()),
            "next_owner_mask" => self.next_owner_mask = Some(owned()),
            "creator_id" => self.creator_id = Some(owned()),
            "last_owner_id" => self.last_owner_id = Some(owned()),
            "group_id" => self.group_id = Some(owned()),
            "owner_id" => self.owner_id = Some(owned()),
            "group_owned" => self.group_owned = Some(owned()),
            "asset_id" => self.asset_id = Some(owned()),
            "type" => self.asset_type = Some(owned()),
            "inv_type" => self.inv_type = Some(owned()),
            "flags" => self.flags = Some(owned()),
            "sale_type" => self.sale_type = Some(owned()),
            "sale_price" => self.sale_price = Some(owned()),
            "name" => self.name = Some(strip_terminator(value)),
            "desc" => self.desc = Some(strip_terminator(value)),
            "creation_date" => self.creation_date = Some(owned()),
            _ => {}
        }
    }

    /// Resolves the collected fields into a [`TaskInventoryItem`], failing on a
    /// missing or malformed required field.
    fn build(self) -> Result<TaskInventoryItem, sl_wire::WireError> {
        let owner_id = parse_uuid_field("owner_id", &require("owner_id", self.owner_id)?)?;
        let group_id = parse_uuid_field("group_id", &require("group_id", self.group_id)?)?;
        // `LLPermissions::exportLegacyStream` writes the line only for a
        // group-owned item, so Second Life's listings carry it only then
        // (OpenSim always writes it); its absence means "not group-owned".
        let group_owned = self.group_owned.is_some_and(|value| value.trim() == "1");
        let asset_uuid = parse_uuid_field("asset_id", &require("asset_id", self.asset_id)?)?;
        Ok(TaskInventoryItem {
            item_id: InventoryKey::from(parse_uuid_field(
                "item_id",
                &require("item_id", self.item_id)?,
            )?),
            parent_task: ObjectKey::from(parse_uuid_field(
                "parent_id",
                &require("parent_id", self.parent_id)?,
            )?),
            permissions: Permissions5 {
                base: Permissions::from_bits(parse_hex_field(
                    "base_mask",
                    &require("base_mask", self.base_mask)?,
                )?),
                owner: Permissions::from_bits(parse_hex_field(
                    "owner_mask",
                    &require("owner_mask", self.owner_mask)?,
                )?),
                group: Permissions::from_bits(parse_hex_field(
                    "group_mask",
                    &require("group_mask", self.group_mask)?,
                )?),
                everyone: Permissions::from_bits(parse_hex_field(
                    "everyone_mask",
                    &require("everyone_mask", self.everyone_mask)?,
                )?),
                next_owner: Permissions::from_bits(parse_hex_field(
                    "next_owner_mask",
                    &require("next_owner_mask", self.next_owner_mask)?,
                )?),
            },
            creator_id: AgentKey::from(parse_uuid_field(
                "creator_id",
                &require("creator_id", self.creator_id)?,
            )?),
            last_owner_id: AgentKey::from(parse_uuid_field(
                "last_owner_id",
                &require("last_owner_id", self.last_owner_id)?,
            )?),
            owner: crate::types::inventory_owner_from_wire(owner_id, group_id, group_owned),
            group: crate::types::group_from_wire(group_id),
            group_owned,
            asset_id: (!asset_uuid.is_nil()).then(|| AssetKey::from(asset_uuid)),
            asset_type: AssetType::from_type_name(&require("type", self.asset_type)?),
            inv_type: InventoryType::from_type_name(&require("inv_type", self.inv_type)?),
            flags: parse_hex_field("flags", &require("flags", self.flags)?)?,
            sale_type: SaleType::from_sale_name(&require("sale_type", self.sale_type)?),
            sale_price: LindenAmount(parse_u64_field(
                "sale_price",
                &require("sale_price", self.sale_price)?,
            )?),
            name: self.name.unwrap_or_default(),
            description: self.desc.unwrap_or_default(),
            creation_date: parse_i32_field(
                "creation_date",
                &require("creation_date", self.creation_date)?,
            )?,
        })
    }
}

/// Returns a required inventory-listing field, or a [`WireError`] naming the
/// missing field.
fn require(field: &'static str, value: Option<String>) -> Result<String, sl_wire::WireError> {
    value.ok_or_else(|| sl_wire::WireError::InvalidScalar {
        field: field.into(),
        value: String::from("(missing)"),
    })
}

/// Strips the trailing `|` terminator LL appends to a text-listing `name`/`desc`
/// value.
fn strip_terminator(value: &str) -> String {
    value.strip_suffix('|').unwrap_or(value).to_owned()
}

/// Parses a text-form hexadecimal `u32` (LL's `UIntToHexString`, no `0x`
/// prefix) strictly.
fn parse_hex_field(field: &'static str, value: &str) -> Result<u32, sl_wire::WireError> {
    u32::from_str_radix(value.trim(), 16).map_err(|_err| sl_wire::WireError::InvalidScalar {
        field: field.into(),
        value: value.to_owned(),
    })
}

/// Parses a text-form `u64` strictly.
fn parse_u64_field(field: &'static str, value: &str) -> Result<u64, sl_wire::WireError> {
    value
        .trim()
        .parse()
        .map_err(|_err| sl_wire::WireError::InvalidScalar {
            field: field.into(),
            value: value.to_owned(),
        })
}

/// Parses a text-form `i32` strictly.
fn parse_i32_field(field: &'static str, value: &str) -> Result<i32, sl_wire::WireError> {
    value
        .trim()
        .parse()
        .map_err(|_err| sl_wire::WireError::InvalidScalar {
            field: field.into(),
            value: value.to_owned(),
        })
}

/// Builds a task-inventory `Xfer` listing — the exact tab-delimited text format
/// OpenSim's `SceneObjectPartInventory.RequestInventoryFile` writes, and the
/// mirror of [`parse_task_inventory`]: a leading `inv_object` block for the
/// virtual `Contents` folder of `task` (the folder id is the holding prim, the
/// parent nil), then one `inv_item` block per item with nested `permissions`
/// and `sale_info` sections, 8-digit lowercase-hex masks, and `|`-terminated
/// `name`/`desc` values. A redacted asset id ([`None`]) writes the nil UUID,
/// exactly as a simulator does for a requester without inventory-edit
/// permission. Unlike OpenSim (which hardcodes `not`/`0`), the item's real
/// sale type and price are written; the parser reads both forms.
pub(crate) fn build_task_inventory(task: ObjectKey, items: &[TaskInventoryItem]) -> String {
    let mut out = String::new();
    out.push_str("\tinv_object\t0\n\t{\n");
    push_listing_line(&mut out, "obj_id", &task.uuid().to_string());
    push_listing_line(&mut out, "parent_id", &Uuid::nil().to_string());
    push_listing_line(&mut out, "type", "category");
    push_listing_line(&mut out, "name", "Contents|");
    out.push_str("\t}\n");
    for item in items {
        let (owner_id, group_id) = crate::types::object_owner_to_wire(item.owner, item.group);
        out.push_str("\tinv_item\t0\n\t{\n");
        push_listing_line(&mut out, "item_id", &item.item_id.uuid().to_string());
        push_listing_line(&mut out, "parent_id", &item.parent_task.uuid().to_string());
        out.push_str("\tpermissions 0\n\t{\n");
        push_listing_line(
            &mut out,
            "base_mask",
            &hex_mask(item.permissions.base.bits()),
        );
        push_listing_line(
            &mut out,
            "owner_mask",
            &hex_mask(item.permissions.owner.bits()),
        );
        push_listing_line(
            &mut out,
            "group_mask",
            &hex_mask(item.permissions.group.bits()),
        );
        push_listing_line(
            &mut out,
            "everyone_mask",
            &hex_mask(item.permissions.everyone.bits()),
        );
        push_listing_line(
            &mut out,
            "next_owner_mask",
            &hex_mask(item.permissions.next_owner.bits()),
        );
        push_listing_line(&mut out, "creator_id", &item.creator_id.uuid().to_string());
        push_listing_line(
            &mut out,
            "last_owner_id",
            &item.last_owner_id.uuid().to_string(),
        );
        push_listing_line(&mut out, "group_id", &group_id.to_string());
        push_listing_line(&mut out, "owner_id", &owner_id.to_string());
        push_listing_line(
            &mut out,
            "group_owned",
            if item.group_owned { "1" } else { "0" },
        );
        out.push_str("\t}\n");
        let asset_id = item
            .asset_id
            .as_ref()
            .map_or_else(Uuid::nil, AssetKey::uuid);
        push_listing_line(&mut out, "asset_id", &asset_id.to_string());
        push_listing_line(&mut out, "type", item.asset_type.to_type_name());
        push_listing_line(&mut out, "inv_type", item.inv_type.to_type_name());
        push_listing_line(&mut out, "flags", &hex_mask(item.flags));
        out.push_str("\tsale_info\t0\n\t{\n");
        push_listing_line(&mut out, "sale_type", item.sale_type.to_sale_name());
        push_listing_line(&mut out, "sale_price", &item.sale_price.0.to_string());
        out.push_str("\t}\n");
        push_listing_line(&mut out, "name", &format!("{}|", item.name));
        push_listing_line(&mut out, "desc", &format!("{}|", item.description));
        push_listing_line(&mut out, "creation_date", &item.creation_date.to_string());
        out.push_str("\t}\n");
    }
    out
}

/// Appends one `\t\t<name>\t<value>\n` listing line (OpenSim's
/// `InventoryStringBuilder.AddNameValueLine`).
fn push_listing_line(out: &mut String, name: &str, value: &str) {
    out.push_str("\t\t");
    out.push_str(name);
    out.push('\t');
    out.push_str(value);
    out.push('\n');
}

/// Formats a permission/flags mask as LL's `UIntToHexString` does: 8 lowercase
/// hex digits, no prefix.
fn hex_mask(bits: u32) -> String {
    format!("{bits:08x}")
}

/// Builds a [`RegionIdentity`] from a `RegionHandshake`'s region-info blocks. The
/// 64-bit flags / protocols come from the optional `RegionInfo4` block (absent on
/// OpenSim and older grids), falling back to the zero-extended 32-bit flags. The
/// `RegionHandshake` does not carry the region handle, so `region_handle` is
/// passed in by the caller (the handle the session has learned for the
/// simulator); its grid coordinates are derived from it.
///
/// # Errors
///
/// Returns a [`WireError`](sl_wire::WireError) when the region name is non-empty
/// but invalid.
pub(crate) fn region_identity(
    handshake: &sl_wire::messages::RegionHandshake,
    region_handle: RegionHandle,
) -> Result<RegionIdentity, sl_wire::WireError> {
    let info = &handshake.region_info;
    let info3 = &handshake.region_info3;
    let product_sku = trimmed_string(&info3.product_sku);
    let product_name = trimmed_string(&info3.product_name);
    let info4 = handshake.region_info4.first();
    let region_flags_extended = info4.map(|i4| RegionFlags::from_bits(i4.region_flags_extended));
    let region_protocols = info4.map_or(0, |i4| i4.region_protocols);
    Ok(RegionIdentity {
        sim_name: sl_wire::region_name_from_wire("SimName", &trimmed_string(&info.sim_name))?,
        region_id: handshake.region_info2.region_id,
        region_handle,
        grid_coordinates: grid_coordinates_from_handle(region_handle),
        region_flags: RegionFlags::from_legacy(info.region_flags),
        region_flags_extended,
        region_protocols,
        maturity: Maturity::from_sim_access(info.sim_access),
        product: ProductType::classify(&product_sku, &product_name),
        product_sku,
        product_name,
        colo_name: trimmed_string(&info3.colo_name),
        cpu_class_id: info3.cpu_class_id,
        cpu_ratio: info3.cpu_ratio,
        sim_owner: info.sim_owner,
        is_estate_manager: info.is_estate_manager,
        water_height: info.water_height,
        billable_factor: info.billable_factor,
        terrain: RegionTerrainComposition {
            detail_textures: [
                info.terrain_detail0,
                info.terrain_detail1,
                info.terrain_detail2,
                info.terrain_detail3,
            ],
            start_heights: [
                info.terrain_start_height00,
                info.terrain_start_height01,
                info.terrain_start_height10,
                info.terrain_start_height11,
            ],
            height_ranges: [
                info.terrain_height_range00,
                info.terrain_height_range01,
                info.terrain_height_range10,
                info.terrain_height_range11,
            ],
        },
    })
}

/// Builds a `RegionHandshake` message from a [`RegionIdentity`] — the server-side
/// inverse of [`region_identity`]. The grid coordinates / handle are *not* wire
/// fields of the handshake (the client derives them from the circuit), so they
/// are not encoded here; the legacy `terrain_base0..3` texture ids are left nil
/// (unused by modern grids).
pub(crate) fn region_handshake_message(
    identity: &RegionIdentity,
) -> sl_wire::messages::RegionHandshake {
    use sl_wire::messages::{
        RegionHandshake, RegionHandshakeRegionInfo2Block, RegionHandshakeRegionInfo3Block,
        RegionHandshakeRegionInfo4Block, RegionHandshakeRegionInfoBlock,
    };
    let nil = Uuid::nil();
    let terrain = &identity.terrain;
    let [detail0, detail1, detail2, detail3] = terrain.detail_textures;
    let [start00, start01, start10, start11] = terrain.start_heights;
    let [range00, range01, range10, range11] = terrain.height_ranges;
    RegionHandshake {
        region_info: RegionHandshakeRegionInfoBlock {
            region_flags: identity.region_flags.legacy_bits(),
            sim_access: identity.maturity.to_sim_access(),
            sim_name: with_nul(&sl_wire::region_name_to_wire(identity.sim_name.as_ref())),
            sim_owner: identity.sim_owner,
            is_estate_manager: identity.is_estate_manager,
            water_height: identity.water_height,
            billable_factor: identity.billable_factor,
            cache_id: nil,
            terrain_base0: nil,
            terrain_base1: nil,
            terrain_base2: nil,
            terrain_base3: nil,
            terrain_detail0: detail0,
            terrain_detail1: detail1,
            terrain_detail2: detail2,
            terrain_detail3: detail3,
            terrain_start_height00: start00,
            terrain_start_height01: start01,
            terrain_start_height10: start10,
            terrain_start_height11: start11,
            terrain_height_range00: range00,
            terrain_height_range01: range01,
            terrain_height_range10: range10,
            terrain_height_range11: range11,
        },
        region_info2: RegionHandshakeRegionInfo2Block {
            region_id: identity.region_id,
        },
        region_info3: RegionHandshakeRegionInfo3Block {
            cpu_class_id: identity.cpu_class_id,
            cpu_ratio: identity.cpu_ratio,
            colo_name: with_nul(&identity.colo_name),
            product_sku: with_nul(&identity.product_sku),
            product_name: with_nul(&identity.product_name),
        },
        // The block carries the protocols too, so it is sent whenever either
        // field has something to say.
        region_info4: if identity.region_flags_extended.is_some() || identity.region_protocols != 0
        {
            vec![RegionHandshakeRegionInfo4Block {
                region_flags_extended: identity.flags().bits(),
                region_protocols: identity.region_protocols,
            }]
        } else {
            Vec::new()
        },
    }
}

/// Builds [`AvatarName`]s from a `UUIDNameReply`'s variable name block.
pub(crate) fn avatar_names(reply: &UUIDNameReply) -> Vec<AvatarName> {
    reply
        .uuid_name_block
        .iter()
        .map(|block| AvatarName {
            id: AgentKey::from(block.id),
            first_name: trimmed_string(&block.first_name),
            last_name: trimmed_string(&block.last_name),
        })
        .collect()
}

/// Builds [`GroupName`]s from a `UUIDGroupNameReply`'s variable name block.
pub(crate) fn group_names(reply: &UUIDGroupNameReply) -> Vec<GroupName> {
    reply
        .uuid_name_block
        .iter()
        .map(|block| GroupName {
            id: GroupKey::from(block.id),
            name: trimmed_string(&block.group_name),
        })
        .collect()
}

/// What an `ExtEnvironment` reply says — to a GET, a PUT or a DELETE alike.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EnvironmentReply {
    /// The environment the land has now.
    Settings(Box<EnvironmentSettings>),
    /// The change was taken, and the reply does not say what the land has now:
    /// OpenSim answers a PUT with `{success: true}` and a DELETE with the
    /// region and message ids beside it. The reference viewer applies nothing
    /// and leaves the refresh to what the grid sends next.
    Accepted,
    /// The grid refused (`success: false`), with its reason when it gave one.
    Refused(String),
    /// Neither an environment nor a verdict.
    Malformed,
}

/// Reads an `ExtEnvironment` reply ([`EnvironmentReply`]).
pub(crate) fn environment_reply_from_llsd(body: &Llsd) -> EnvironmentReply {
    let verdict = body.get("success").and_then(Llsd::as_bool);
    if verdict == Some(false) {
        return EnvironmentReply::Refused(
            body.get("message")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
        );
    }
    match (environment_from_llsd(body), verdict) {
        (Some(settings), _) => EnvironmentReply::Settings(Box::new(settings)),
        (None, Some(true)) => EnvironmentReply::Accepted,
        (None, _) => EnvironmentReply::Malformed,
    }
}

/// Whether an `ExtEnvironment` PUT or DELETE reply took the change without
/// saying what the land has now, so a driver has to ask (a GET) to answer its
/// caller with the stored settings, as it does on a grid that sends them.
#[must_use]
pub fn environment_reply_needs_refetch(body: &Llsd) -> bool {
    environment_reply_from_llsd(body) == EnvironmentReply::Accepted
}

/// Parses an `ExtEnvironment` GET reply (the
/// [`Command::RequestEnvironment`](crate::Command::RequestEnvironment) result)
/// into [`EnvironmentSettings`]. Returns `None` if the `environment` envelope is
/// absent (e.g. a failure reply).
pub(crate) fn environment_from_llsd(body: &Llsd) -> Option<EnvironmentSettings> {
    let env = body.get("environment")?;
    let alt = env.get("track_altitudes");
    let altitude = |index: usize| {
        alt.and_then(|a| a.index(index))
            .and_then(Llsd::as_f32)
            .unwrap_or(0.0)
    };
    Some(EnvironmentSettings {
        parcel_id: i32_member(env, "parcel_id"),
        region_id: uuid_member(env, "region_id"),
        day_length: i32_member(env, "day_length"),
        day_offset: i32_member(env, "day_offset"),
        flags: u32_member(env, "flags"),
        env_version: i32_member(env, "env_version"),
        track_altitudes: [altitude(0), altitude(1), altitude(2)],
        day_cycle: day_cycle_from_llsd(env.get("day_cycle")),
        day_asset: env.get("day_asset").and_then(Llsd::as_uuid),
        day_names: day_names_from_llsd(env.get("day_names")),
    })
}

/// Parses the `day_names` member of an `ExtEnvironment` reply, which the grid
/// sends in one of two shapes — a string naming the whole day cycle, or an
/// array naming each track (the reference's `EnvironmentInfo::extract`).
fn day_names_from_llsd(names: Option<&Llsd>) -> DayNames {
    match names {
        Some(Llsd::String(name)) => DayNames::Cycle(name.clone()),
        Some(array @ Llsd::Array(_)) => {
            let mut tracks: [String; TRACK_MAX] = Default::default();
            for (track, slot) in tracks.iter_mut().enumerate() {
                if let Some(name) = array.index(track).and_then(Llsd::as_str) {
                    name.clone_into(slot);
                }
            }
            DayNames::Tracks(tracks)
        }
        _ => DayNames::Unnamed,
    }
}

/// Serializes a [`DayNames`] back to the `day_names` member, in the shape it
/// came in. [`DayNames::Unnamed`] has no member at all, which is what a grid
/// that publishes an inline cycle sends.
fn day_names_to_llsd(names: &DayNames) -> Option<Llsd> {
    match names {
        DayNames::Unnamed => None,
        DayNames::Cycle(name) => Some(Llsd::String(name.clone())),
        DayNames::Tracks(tracks) => Some(Llsd::Array(
            tracks
                .iter()
                .map(|name| Llsd::String(name.clone()))
                .collect(),
        )),
    }
}

/// Parses an `ExtEnvironment` PUT body (the reference viewer's
/// `coroUpdateEnvironment` shape) into an [`EnvironmentUpdate`] — the inverse of
/// [`build_environment_update_request`] (server side). Each optional field is
/// `Some` only when the client sent it. Returns `None` if the `environment`
/// envelope is absent (a malformed request).
pub(crate) fn environment_update_from_llsd(body: &Llsd) -> Option<EnvironmentUpdate> {
    let env = body.get("environment")?;
    let track_altitudes = env.get("track_altitudes").map(|alt| {
        let altitude = |index: usize| alt.index(index).and_then(Llsd::as_f32).unwrap_or(0.0);
        [altitude(0), altitude(1), altitude(2)]
    });
    Some(EnvironmentUpdate {
        day_length: env.get("day_length").and_then(Llsd::as_i32),
        day_offset: env.get("day_offset").and_then(Llsd::as_i32),
        track_altitudes,
        day_cycle: env
            .get("day_cycle")
            .map(|cycle| day_cycle_from_llsd(Some(cycle))),
        day_asset: env.get("day_asset").and_then(Llsd::as_uuid),
        day_name: env
            .get("day_name")
            .and_then(Llsd::as_str)
            .map(str::to_owned),
        flags: u32_member(env, "flags"),
    })
}

/// Decode a single **sky** settings asset (`AT_SETTINGS` — an `LLSettingsSky`
/// serialized as LLSD, e.g. the reference viewer's `KNOWN_SKY_*` library skies)
/// into [`SkySettings`], tagging the frame with `name`. Returns `None` when the
/// payload is not a sky settings map (a water or day-cycle asset, or a failure
/// reply).
///
/// A settings asset's LLSD is the same sky map the day-cycle decode reads per
/// frame — `type` is `"sky"` plus the WindLight / EEP fields — so this shares the
/// per-frame `sky_settings_from_llsd`. Fetching a sky asset by UUID and
/// decoding it here lets the viewer render the *exact* skies Firestorm loads
/// (the `World ▸ Environment` presets), so a renderer comparison uses identical
/// input.
#[must_use]
pub fn sky_settings_from_asset(name: &str, llsd: &Llsd) -> Option<SkySettings> {
    // A settings asset tags its kind (`LLSettingsBase::SETTING_TYPE`); only a sky
    // asset yields a sky frame.
    if string_member(llsd, "type") != "sky" {
        return None;
    }
    Some(sky_settings_from_llsd(name, llsd))
}

/// Decode a single **water** settings asset (`AT_SETTINGS` — an `LLSettingsWater`
/// serialized as LLSD) into [`WaterSettings`], tagging the frame with `name`.
/// Returns `None` when the payload is not a water settings map. The water
/// counterpart of [`sky_settings_from_asset`] — EEP settings assets come in
/// `"sky"`, `"water"`, and `"daycycle"` kinds.
#[must_use]
pub fn water_settings_from_asset(name: &str, llsd: &Llsd) -> Option<WaterSettings> {
    if string_member(llsd, "type") != "water" {
        return None;
    }
    Some(water_settings_from_llsd(name, llsd))
}

/// Decode a whole **day cycle** settings asset (`AT_SETTINGS` — an
/// `LLSettingsDay` serialized as LLSD) into [`DayCycle`], tagging the cycle with
/// `name`. Returns `None` when the payload is not a day-cycle settings map.
///
/// A day-cycle asset's LLSD is the same map the `ExtEnvironment` envelope
/// carries under `day_cycle`, so this shares `day_cycle_from_llsd`; only the
/// `type` tag distinguishes the asset from the envelope member.
#[must_use]
pub fn day_cycle_from_asset(name: &str, llsd: &Llsd) -> Option<DayCycle> {
    if string_member(llsd, "type") != "daycycle" {
        return None;
    }
    let mut cycle = day_cycle_from_llsd(Some(llsd));
    // The caller's name wins, as it does for the single-frame kinds: it is the
    // inventory item's name (or the asset id), which is what a viewer shows.
    name.clone_into(&mut cycle.name);
    Some(cycle)
}

/// Decode a downloaded EEP settings asset (`AT_SETTINGS`) into an
/// [`EnvironmentAsset`] — a sky frame, a water frame, or a day cycle — tagging
/// it with `name`. Returns `None` when the bytes do not parse as LLSD, or are
/// none of the three settings kinds (a failure reply, say).
///
/// This is the viewer's entry point for the `World ▸ Environment` **Modern**
/// presets: fetching one of the reference viewer's `KNOWN_SKY_*` library skies by
/// UUID and decoding it here renders the *exact* environment Firestorm loads, so a
/// renderer comparison uses byte-identical input. It is also how an environment
/// *inventory* item is read, which is where the day-cycle kind arrives.
#[must_use]
pub fn environment_asset_from_bytes(name: &str, bytes: &[u8]) -> Option<EnvironmentAsset> {
    let llsd = settings_asset_llsd(bytes)?;
    if let Some(sky) = sky_settings_from_asset(name, &llsd) {
        return Some(EnvironmentAsset::Sky(Box::new(sky)));
    }
    if let Some(water) = water_settings_from_asset(name, &llsd) {
        return Some(EnvironmentAsset::Water(water));
    }
    day_cycle_from_asset(name, &llsd).map(|cycle| EnvironmentAsset::DayCycle(Box::new(cycle)))
}

/// Encode an [`EnvironmentAsset`] as the `AT_SETTINGS` asset bytes a grid
/// serves and the reference viewer uploads — the inverse of
/// [`environment_asset_from_bytes`].
///
/// The body is notation LLSD behind the `<? llsd/notation ?>` header line,
/// matching `LLSettingsVOBase::createInventoryItem` /
/// `updateInventoryItem` (`indra/newview/llsettingsvo.cpp`), which serialize the
/// settings map with `LLSDSerialize::LLSD_NOTATION`. Nothing in the workspace
/// wrote one before, so an EEP fixture could only reach a region over the
/// `ExtEnvironment` capability, never through an inventory item or an asset id.
#[must_use]
pub fn environment_asset_to_bytes(asset: &EnvironmentAsset) -> Vec<u8> {
    let llsd = match asset {
        EnvironmentAsset::Sky(sky) => sky_settings_to_llsd(sky),
        EnvironmentAsset::Water(water) => water_settings_to_llsd(water),
        EnvironmentAsset::DayCycle(cycle) => day_cycle_to_llsd(cycle),
    };
    to_llsd_serialized(&llsd, LlsdEncoding::Notation)
}

/// Overlay the LLSD `values` an **experience** pushed onto `sky`, returning the
/// frame that results — the reference's `LLSettingsInjected::injectExperienceValues`
/// (one `injectSetting` per key) followed by `applyInjections`, which assigns
/// each override into a clone of the source settings map before reloading it.
///
/// The overlay is **shallow**, exactly as the reference's `settings[key] = value`
/// is. That has one consequence worth knowing about rather than discovering: the
/// seven legacy-haze values are read out of the frame's `legacy_haze` sub-map
/// first (`get_color` / `get_float`, `llsettingssky.cpp`), so a push naming
/// `ambient` at the top level is shadowed by the sub-map an EEP sky always
/// carries and changes nothing. The reference behaves the same way; injecting a
/// whole replacement `legacy_haze` map is what works on both.
///
/// `values` that is not a map leaves `sky` unchanged — a push that carries no
/// keys asks for nothing.
#[must_use]
pub fn sky_with_pushed_values(sky: &SkySettings, values: &Llsd) -> SkySettings {
    sky_with_blended_values(sky, values, &BTreeMap::new())
}

/// [`sky_with_pushed_values`] with a per-key **mix**: a key listed in `mixes`
/// lands only `mix` of the way from the frame's own value to the pushed one,
/// rather than replacing it outright. A key absent from `mixes` is assigned
/// whole, as [`sky_with_pushed_values`] assigns every key.
///
/// This is the reference's `applyInjections` in full: an injection scheduled by
/// `injectSetting` (a push whose transition is over `0.1` seconds) interpolates
/// **that key** from the value underneath toward the injected one and lets every
/// other key alone, rather than cross-fading the whole environment. A mix of
/// `1.0` is the plain overlay, and a mix of `0.0` leaves the key at the frame's
/// own value.
#[must_use]
pub fn sky_with_blended_values(
    sky: &SkySettings,
    values: &Llsd,
    mixes: &BTreeMap<String, f32>,
) -> SkySettings {
    let Some(overrides) = values.as_map() else {
        return sky.clone();
    };
    let mut frame = sky_settings_to_llsd(sky);
    overlay_llsd_map(&mut frame, overrides, mixes);
    sky_settings_from_llsd(&sky.name, &frame)
}

/// [`sky_with_pushed_values`] for a water frame — the same shallow overlay, over
/// `LLSettingsWater`'s own keys.
#[must_use]
pub fn water_with_pushed_values(water: &WaterSettings, values: &Llsd) -> WaterSettings {
    water_with_blended_values(water, values, &BTreeMap::new())
}

/// [`sky_with_blended_values`] for a water frame.
#[must_use]
pub fn water_with_blended_values(
    water: &WaterSettings,
    values: &Llsd,
    mixes: &BTreeMap<String, f32>,
) -> WaterSettings {
    let Some(overrides) = values.as_map() else {
        return water.clone();
    };
    let mut frame = water_settings_to_llsd(water);
    overlay_llsd_map(&mut frame, overrides, mixes);
    water_settings_from_llsd(&water.name, &frame)
}

/// Assign each entry of `overrides` into `target`, replacing whatever was there
/// — or, for a key `mixes` names, blending that far toward it from what was
/// there. A no-op when `target` is not a map.
fn overlay_llsd_map(
    target: &mut Llsd,
    overrides: &HashMap<String, Llsd>,
    mixes: &BTreeMap<String, f32>,
) {
    let Llsd::Map(entries) = target else {
        return;
    };
    for (key, value) in overrides {
        let blended = match mixes.get(key) {
            Some(mix) => entries.get(key).map_or_else(
                || value.clone(),
                |from| blend_llsd_value(key, from, value, *mix),
            ),
            None => value.clone(),
        };
        drop(entries.insert(key.clone(), blended));
    }
}

/// Past which mix a value that cannot be interpolated switches over — the
/// reference's `BREAK_POINT` (`llsettingsbase.cpp`).
const BLEND_BREAK_POINT: f32 = 0.5;

/// Interpolate one settings value `mix` of the way from `from` to `to` — the
/// reference's `LLSettingsBase::interpolateSDValue`.
///
/// Numbers lerp (integers rounding), maps and arrays recurse element-wise, and
/// anything else — strings, uuids, booleans, a pair whose LLSD kinds disagree —
/// switches at [`BLEND_BREAK_POINT`], because there is no halfway between two of
/// them. The two rotation keys slerp rather than lerping their four components,
/// which is the reference's `getSlerpKeys`: lerping a quaternion's components
/// walks off the unit sphere and puts the sun somewhere neither end asked for.
fn blend_llsd_value(key: &str, from: &Llsd, to: &Llsd, mix: f32) -> Llsd {
    /// Linear interpolation, clamped to the two ends.
    fn lerp(from: f64, to: f64, mix: f32) -> f64 {
        from + (to - from) * f64::from(mix.clamp(0.0, 1.0))
    }
    /// Rounds a value the caller has already bounded by two `i32`s back to an
    /// `i32`. There is no `f64 → i32` conversion without a cast, so the cast
    /// lints are expected here, as they are for the terrain coefficients.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "the lerp of two i32 endpoints lies between them, so it fits an i32"
    )]
    const fn round_to_i32(value: f64) -> i32 {
        value.round() as i32
    }
    match (from, to) {
        (Llsd::Integer(from), Llsd::Integer(to)) => {
            Llsd::Integer(round_to_i32(lerp(f64::from(*from), f64::from(*to), mix)))
        }
        (Llsd::Real(from), Llsd::Real(to)) => Llsd::Real(lerp(*from, *to, mix)),
        (Llsd::Array(from), Llsd::Array(to)) if is_slerp_key(key) => {
            slerp_llsd_rotation(from, to, mix)
        }
        (Llsd::Array(from), Llsd::Array(to)) => Llsd::Array(
            (0..from.len().max(to.len()))
                .map(|index| match (from.get(index), to.get(index)) {
                    (Some(from), Some(to)) => blend_llsd_value(key, from, to, mix),
                    // Only one side has this element; there is nothing to
                    // interpolate against, so it passes through.
                    (Some(only), None) | (None, Some(only)) => only.clone(),
                    (None, None) => Llsd::Undef,
                })
                .collect(),
        ),
        (Llsd::Map(from), Llsd::Map(to)) => Llsd::Map(
            from.keys()
                .chain(to.keys())
                .map(|key_name| {
                    let value = match (from.get(key_name), to.get(key_name)) {
                        (Some(from), Some(to)) => blend_llsd_value(key_name, from, to, mix),
                        (Some(only), None) | (None, Some(only)) => only.clone(),
                        (None, None) => Llsd::Undef,
                    };
                    (key_name.clone(), value)
                })
                .collect(),
        ),
        _ => {
            if mix > BLEND_BREAK_POINT {
                to.clone()
            } else {
                from.clone()
            }
        }
    }
}

/// Whether `key` names one of the two rotations the reference slerps rather than
/// lerping component-wise (`LLSettingsSky::getSlerpKeys`).
fn is_slerp_key(key: &str) -> bool {
    matches!(key, "sun_rotation" | "moon_rotation")
}

/// Spherically interpolate two LLSD quaternion arrays (`[x, y, z, w]`), falling
/// back to the destination for anything that is not one.
fn slerp_llsd_rotation(from: &[Llsd], to: &[Llsd], mix: f32) -> Llsd {
    let read = |value: &[Llsd]| -> Option<Rotation> {
        Some(Rotation {
            x: value.first()?.as_f32()?,
            y: value.get(1)?.as_f32()?,
            z: value.get(2)?.as_f32()?,
            s: value.get(3)?.as_f32()?,
        })
    };
    let (Some(start), Some(end)) = (read(from), read(to)) else {
        return Llsd::Array(to.to_vec());
    };
    let blended = crate::types::environment::slerp_rotation(&start, &end, mix.clamp(0.0, 1.0));
    Llsd::Array(vec![
        Llsd::Real(f64::from(blended.x)),
        Llsd::Real(f64::from(blended.y)),
        Llsd::Real(f64::from(blended.z)),
        Llsd::Real(f64::from(blended.s)),
    ])
}

/// Parse a settings-asset payload into LLSD, in whichever of the three
/// encodings it arrives in — [`parse_llsd_serialized`], which is the
/// reference's `LLSDSerialize::deserialize`.
///
/// A settings asset is one of the payloads whose surrounding protocol does not
/// say how it is encoded, so it carries an optional `<? … ?>` header line and
/// the reader honours it. `None` here for a payload that decodes as none of
/// them: the caller's next step is to ask what *kind* of settings it holds, and
/// there is nothing to ask.
fn settings_asset_llsd(bytes: &[u8]) -> Option<Llsd> {
    parse_llsd_serialized(bytes).ok()
}

/// Parses a day-cycle `OSDMap` into a [`DayCycle`]: its tracks (track 0 water, the
/// rest sky) and its named sky/water frames. An absent cycle yields an empty one.
fn day_cycle_from_llsd(value: Option<&Llsd>) -> DayCycle {
    let name = value
        .map(|cycle| string_member(cycle, "name"))
        .unwrap_or_default();
    let mut sky_frames = BTreeMap::new();
    let mut water_frames = BTreeMap::new();
    if let Some(frames) = value
        .and_then(|cycle| cycle.get("frames"))
        .and_then(Llsd::as_map)
    {
        for (frame_name, frame) in frames {
            if frame.get("type").and_then(Llsd::as_str) == Some("water") {
                drop(water_frames.insert(
                    frame_name.clone(),
                    water_settings_from_llsd(frame_name, frame),
                ));
            } else {
                drop(sky_frames.insert(
                    frame_name.clone(),
                    sky_settings_from_llsd(frame_name, frame),
                ));
            }
        }
    }
    let tracks = value
        .and_then(|cycle| cycle.get("tracks"))
        .and_then(Llsd::as_array)
        .map(|array| array.iter().map(track_from_llsd).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut iter = tracks.into_iter();
    let water_track = iter.next().unwrap_or_default();
    let sky_tracks = iter.collect();
    DayCycle {
        name,
        water_track,
        sky_tracks,
        sky_frames,
        water_frames,
    }
}

/// Parses one track (an array of `{key_keyframe, key_name}` maps) into its
/// [`DayCycleFrame`] keyframes.
fn track_from_llsd(track: &Llsd) -> Vec<DayCycleFrame> {
    track
        .as_array()
        .map(|frames| {
            frames
                .iter()
                .map(|frame| DayCycleFrame {
                    keyframe: f32_member(frame, "key_keyframe"),
                    name: string_member(frame, "key_name"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a sky frame `OSDMap` into [`SkySettings`].
///
/// The seven legacy-haze values are looked up in **three** places, in the
/// reference's own order (`get_float` / `get_color`,
/// `indra/llinventory/llsettingssky.cpp`): the frame's `legacy_haze` sub-map,
/// then the frame itself, then the viewer's built-in default. All three are
/// real: a sky the reference saved writes each value into whichever of the two
/// places it was read from (`set_legacy`), so an asset in the wild can hold
/// them either way — and one that holds them at the top level used to decode
/// here as a black, hazeless sky, because only the sub-map was read and the
/// fallback was zero rather than the default.
fn sky_settings_from_llsd(name: &str, sky: &Llsd) -> SkySettings {
    let haze = sky.get("legacy_haze");
    // The built-in defaults, stated once: the same frame `legacy_windlight_default`
    // builds, which is the reference's `LLSettingsSky::defaults()` plus the haze
    // fallbacks `get_float` / `get_color` carry.
    let fallback = SkySettings::legacy_windlight_default(name);
    let haze_f32 = |key: &str, default: f32| {
        haze.and_then(|block| block.get(key))
            .or_else(|| sky.get(key))
            .and_then(Llsd::as_f32)
            .unwrap_or(default)
    };
    let haze_color = |key: &str, default: Color| {
        haze.and_then(|block| block.get(key))
            .or_else(|| sky.get(key))
            .map_or(default, |value| color_from_llsd(Some(value)))
    };
    SkySettings {
        name: name.to_owned(),
        sun_rotation: rotation_from_llsd(sky.get("sun_rotation")),
        moon_rotation: rotation_from_llsd(sky.get("moon_rotation")),
        sunlight_color: color_alpha_from_llsd(sky.get("sunlight_color")),
        ambient: haze_color("ambient", fallback.ambient),
        blue_horizon: haze_color("blue_horizon", fallback.blue_horizon),
        blue_density: haze_color("blue_density", fallback.blue_density),
        haze_horizon: haze_f32("haze_horizon", fallback.haze_horizon),
        haze_density: haze_f32("haze_density", fallback.haze_density),
        density_multiplier: haze_f32("density_multiplier", fallback.density_multiplier),
        distance_multiplier: haze_f32("distance_multiplier", fallback.distance_multiplier),
        max_y: f32_member(sky, "max_y"),
        gamma: f32_member(sky, "gamma"),
        // Top-level EEP-only setting; absent on a legacy sky, so `0.0` there.
        reflection_probe_ambiance: f32_member(sky, "reflection_probe_ambiance"),
        cloud_color: color_from_llsd(sky.get("cloud_color")),
        cloud_pos_density1: cloud_pos_density_from_llsd(sky.get("cloud_pos_density1")),
        cloud_pos_density2: cloud_pos_density_from_llsd(sky.get("cloud_pos_density2")),
        cloud_scale: f32_member(sky, "cloud_scale"),
        cloud_scroll_rate: vec2_from_llsd(sky.get("cloud_scroll_rate")),
        cloud_shadow: f32_member(sky, "cloud_shadow"),
        cloud_variance: f32_member(sky, "cloud_variance"),
        glow: glow_from_llsd(sky.get("glow")),
        star_brightness: f32_member(sky, "star_brightness"),
        sun_scale: f32_member(sky, "sun_scale"),
        moon_scale: f32_member(sky, "moon_scale"),
        moon_brightness: f32_member(sky, "moon_brightness"),
        sun_arc_radians: f32_member(sky, "sun_arc_radians"),
        droplet_radius: f32_member(sky, "droplet_radius"),
        ice_level: f32_member(sky, "ice_level"),
        moisture_level: f32_member(sky, "moisture_level"),
        sky_top_radius: f32_member(sky, "sky_top_radius"),
        sky_bottom_radius: f32_member(sky, "sky_bottom_radius"),
        planet_radius: f32_member(sky, "planet_radius"),
        sun_texture: optional_texture_member(sky, "sun_id"),
        moon_texture: optional_texture_member(sky, "moon_id"),
        cloud_texture: optional_texture_member(sky, "cloud_id"),
        bloom_texture: optional_texture_member(sky, "bloom_id"),
        halo_texture: optional_texture_member(sky, "halo_id"),
        rainbow_texture: optional_texture_member(sky, "rainbow_id"),
        // Carried, never read: the reference no longer reads the two dome
        // values either, but it still writes them, so an asset that has them
        // keeps them.
        dome_offset: sky.get("dome_offset").and_then(Llsd::as_f32),
        dome_radius: sky.get("dome_radius").and_then(Llsd::as_f32),
        rayleigh_config: density_profile_from_llsd(
            sky.get("rayleigh_config"),
            DensityLayer::rayleigh_default,
        ),
        mie_config: density_profile_from_llsd(sky.get("mie_config"), DensityLayer::mie_default),
        absorption_config: density_profile_from_llsd(
            sky.get("absorption_config"),
            DensityLayer::absorption_default,
        ),
    }
}

/// Parses one of a sky's density profiles, falling back to `default` when the
/// key is absent or empty.
///
/// A grid always sends all three — the reference requires them — so the
/// fallback is for a hand-written fixture rather than for the wire, and it
/// matters because what this function returns is what gets *sent* again: a
/// profile decoded as empty and re-encoded as empty is a sky the reference
/// throws away.
fn density_profile_from_llsd(
    profile: Option<&Llsd>,
    default: fn() -> Vec<DensityLayer>,
) -> Vec<DensityLayer> {
    let layers: Vec<DensityLayer> = profile
        .and_then(Llsd::as_array)
        .map(|layers| {
            layers
                .iter()
                .map(|layer| DensityLayer {
                    width: f32_member(layer, "width"),
                    exp_term: f32_member(layer, "exp_term"),
                    exp_scale: f32_member(layer, "exp_scale"),
                    linear_term: f32_member(layer, "linear_term"),
                    constant_term: f32_member(layer, "constant_term"),
                    anisotropy: layer
                        .get("anisotropy")
                        .map(|_value| f32_member(layer, "anisotropy")),
                })
                .collect()
        })
        .unwrap_or_default();
    if layers.is_empty() { default() } else { layers }
}

/// Parses a water frame `OSDMap` into [`WaterSettings`].
fn water_settings_from_llsd(name: &str, water: &Llsd) -> WaterSettings {
    WaterSettings {
        name: name.to_owned(),
        blur_multiplier: f32_member(water, "blur_multiplier"),
        fresnel_offset: f32_member(water, "fresnel_offset"),
        fresnel_scale: f32_member(water, "fresnel_scale"),
        normal_scale: scale_from_llsd(water.get("normal_scale")),
        normal_map: optional_texture_member(water, "normal_map"),
        scale_above: f32_member(water, "scale_above"),
        scale_below: f32_member(water, "scale_below"),
        transparent_texture: optional_texture_member(water, "transparent_texture"),
        underwater_fog_mod: f32_member(water, "underwater_fog_mod"),
        water_fog_color: color_from_llsd(water.get("water_fog_color")),
        water_fog_density: f32_member(water, "water_fog_density"),
        wave1_direction: vec2_from_llsd(water.get("wave1_direction")),
        wave2_direction: vec2_from_llsd(water.get("wave2_direction")),
    }
}

#[cfg(test)]
mod settings_asset_tests {
    use pretty_assertions::assert_eq;
    use sl_wire::Llsd;

    use super::{
        DayNames, EnvironmentAsset, SkySettings, WaterSettings, day_cycle_from_asset,
        day_cycle_from_llsd, day_names_from_llsd, environment_asset_from_bytes,
        environment_asset_to_bytes, llsd_map, sky_settings_from_asset, sky_settings_from_llsd,
        water_settings_from_asset, water_settings_from_llsd,
    };

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    /// Whether two settings values are the same number. The crate forbids a
    /// strict `==` on floats, and the values here travel as LLSD reals
    /// (`f64`) before landing in an `f32` field, so an exact bit comparison is
    /// not the claim being made anyway.
    fn close(left: f32, right: f32) -> bool {
        (left - right).abs() < 1e-6
    }

    /// An LLSD real array, the shape every colour / vector settings value takes.
    fn reals(values: &[f32]) -> Llsd {
        Llsd::Array(values.iter().map(|v| Llsd::Real(f64::from(*v))).collect())
    }

    /// One keyframe of a day-cycle track: the `{key_keyframe, key_name}` map
    /// `track_from_llsd` reads.
    fn keyframe(at: f32, name: &str) -> Llsd {
        llsd_map(vec![
            ("key_keyframe", Llsd::Real(f64::from(at))),
            ("key_name", Llsd::String(name.to_owned())),
        ])
    }

    /// A settings map of the given `type` kind carrying `extra` members.
    fn settings_map(kind: &str, extra: Vec<(&str, Llsd)>) -> Llsd {
        let mut entries = vec![("type", Llsd::String(kind.to_owned()))];
        entries.extend(extra);
        llsd_map(entries)
    }

    /// The `type` tag is what tells the three settings kinds apart: the same
    /// LLSD map is a sky, a water frame or a day cycle by that member alone, and
    /// each decoder refuses the other two kinds rather than returning a frame
    /// built from absent members. An untagged (or unknown-kind) map is none of
    /// them.
    #[test]
    fn the_type_tag_selects_the_settings_kind() {
        let sky = settings_map("sky", vec![("max_y", Llsd::Real(1605.0))]);
        let water = settings_map("water", vec![("water_fog_density", Llsd::Real(4.0))]);
        let cycle = settings_map("daycycle", vec![]);
        let untagged = llsd_map(vec![("max_y", Llsd::Real(1605.0))]);

        assert!(sky_settings_from_asset("S", &sky).is_some());
        assert_eq!(sky_settings_from_asset("S", &water), None);
        assert_eq!(sky_settings_from_asset("S", &cycle), None);
        assert_eq!(sky_settings_from_asset("S", &untagged), None);

        assert!(water_settings_from_asset("W", &water).is_some());
        assert_eq!(water_settings_from_asset("W", &sky), None);
        assert_eq!(water_settings_from_asset("W", &untagged), None);

        assert!(day_cycle_from_asset("D", &cycle).is_some());
        assert_eq!(day_cycle_from_asset("D", &sky), None);
        assert_eq!(day_cycle_from_asset("D", &untagged), None);
    }

    /// The name a decoded asset carries is the **caller's** — the inventory
    /// item's name, or the asset id — not the one written inside the payload,
    /// for all three kinds. A day cycle's own `name` member is overwritten for
    /// exactly that reason, which is what a viewer shows in its environment
    /// list.
    #[test]
    fn the_callers_name_tags_every_kind() -> Result<(), TestError> {
        let sky = sky_settings_from_asset(
            "Inventory Sky",
            &settings_map("sky", vec![("name", Llsd::String("Asset Sky".to_owned()))]),
        )
        .ok_or("a sky asset")?;
        assert_eq!(sky.name, "Inventory Sky");

        let water = water_settings_from_asset(
            "Inventory Water",
            &settings_map("water", vec![("name", Llsd::String("Asset".to_owned()))]),
        )
        .ok_or("a water asset")?;
        assert_eq!(water.name, "Inventory Water");

        let cycle = day_cycle_from_asset(
            "Inventory Cycle",
            &settings_map(
                "daycycle",
                vec![("name", Llsd::String("Asset Cycle".to_owned()))],
            ),
        )
        .ok_or("a day-cycle asset")?;
        assert_eq!(cycle.name, "Inventory Cycle");
        Ok(())
    }

    /// A day cycle's tracks are positional: **track 0 is water** and the rest
    /// are sky tracks, ground up. Its frames share one name namespace and are
    /// sorted into the sky or water map by each frame's own `type` tag, with an
    /// untagged frame read as a sky (the shape a legacy WindLight cycle has).
    /// The keyframes keep the order and the positions the track sent.
    #[test]
    fn a_day_cycle_splits_the_water_track_from_the_sky_tracks() -> Result<(), TestError> {
        let cycle = day_cycle_from_llsd(Some(&llsd_map(vec![
            ("name", Llsd::String("Test Cycle".to_owned())),
            (
                "frames",
                llsd_map(vec![
                    (
                        "Noon",
                        settings_map("sky", vec![("max_y", Llsd::Real(1605.0))]),
                    ),
                    (
                        "Calm",
                        settings_map("water", vec![("water_fog_density", Llsd::Real(4.0))]),
                    ),
                    // No `type` member at all: read as a sky frame.
                    ("Legacy", llsd_map(vec![("gamma", Llsd::Real(1.0))])),
                ]),
            ),
            (
                "tracks",
                Llsd::Array(vec![
                    // Track 0: water.
                    Llsd::Array(vec![keyframe(0.0, "Calm")]),
                    // Track 1: the surface sky track.
                    Llsd::Array(vec![keyframe(0.25, "Noon"), keyframe(0.75, "Legacy")]),
                    // Track 2: an altitude track, empty.
                    Llsd::Array(Vec::new()),
                ]),
            ),
        ])));

        assert_eq!(cycle.name, "Test Cycle");
        assert_eq!(
            cycle
                .water_track
                .iter()
                .map(|frame| (frame.keyframe, frame.name.clone()))
                .collect::<Vec<_>>(),
            vec![(0.0, "Calm".to_owned())]
        );
        assert_eq!(cycle.sky_tracks.len(), 2);
        assert_eq!(
            cycle
                .sky_tracks
                .first()
                .ok_or("the surface sky track")?
                .iter()
                .map(|frame| (frame.keyframe, frame.name.clone()))
                .collect::<Vec<_>>(),
            vec![(0.25, "Noon".to_owned()), (0.75, "Legacy".to_owned())]
        );
        assert!(cycle.sky_tracks.get(1).is_some_and(Vec::is_empty));
        assert_eq!(
            cycle.sky_frames.keys().collect::<Vec<_>>(),
            vec!["Legacy", "Noon"]
        );
        assert_eq!(cycle.water_frames.keys().collect::<Vec<_>>(), vec!["Calm"]);
        // Each frame decoded as its own kind, keyed by its name.
        assert_eq!(
            cycle.sky_frames.get("Noon").map(|sky| sky.max_y),
            Some(1605.0)
        );
        assert_eq!(
            cycle
                .water_frames
                .get("Calm")
                .map(|water| water.water_fog_density),
            Some(4.0)
        );
        Ok(())
    }

    /// An absent or malformed cycle decodes to an empty one rather than to
    /// nothing: no name, no tracks, no frames. A track that is not an array
    /// contributes no keyframes, and a keyframe map missing its members falls
    /// back to position `0.0` and the empty name (which no frame answers to).
    #[test]
    fn a_missing_or_malformed_day_cycle_decodes_to_an_empty_one() -> Result<(), TestError> {
        let empty = day_cycle_from_llsd(None);
        assert_eq!(empty.name, "");
        assert!(empty.water_track.is_empty());
        assert!(empty.sky_tracks.is_empty());
        assert!(empty.sky_frames.is_empty());

        let malformed = day_cycle_from_llsd(Some(&llsd_map(vec![
            ("frames", Llsd::Integer(7)),
            (
                "tracks",
                Llsd::Array(vec![
                    // Not an array: no keyframes.
                    Llsd::String("nonsense".to_owned()),
                    Llsd::Array(vec![llsd_map(vec![])]),
                ]),
            ),
        ])));
        assert!(malformed.water_track.is_empty());
        assert!(malformed.sky_frames.is_empty());
        let sky_track = malformed.sky_tracks.first().ok_or("one sky track")?;
        assert_eq!(
            sky_track
                .iter()
                .map(|frame| (frame.keyframe, frame.name.clone()))
                .collect::<Vec<_>>(),
            vec![(0.0, String::new())]
        );
        Ok(())
    }

    /// The seven legacy-haze values are looked up in three places in the
    /// reference's own order: the frame's `legacy_haze` sub-map, then the frame
    /// itself, then the viewer's built-in default. All three occur in the wild —
    /// a sky the reference saved writes each value back wherever it read it — and
    /// a frame carrying none of them must decode to the *default* haze rather
    /// than to zero, which is the black, hazeless sky this used to produce.
    #[test]
    fn legacy_haze_is_read_from_the_sub_map_then_the_frame_then_the_default() {
        let default = SkySettings::legacy_windlight_default("Default");

        // The sub-map wins over a top-level value of the same name.
        let both = sky_settings_from_llsd(
            "Both",
            &llsd_map(vec![
                (
                    "legacy_haze",
                    llsd_map(vec![
                        ("haze_density", Llsd::Real(0.75)),
                        ("ambient", reals(&[0.1, 0.2, 0.3])),
                    ]),
                ),
                ("haze_density", Llsd::Real(0.25)),
                ("ambient", reals(&[0.9, 0.9, 0.9])),
            ]),
        );
        assert!(close(both.haze_density, 0.75));
        assert!(close(both.ambient.red(), 0.1));

        // With no sub-map, the frame's own top-level values are read.
        let top_level = sky_settings_from_llsd(
            "Top",
            &llsd_map(vec![
                ("haze_density", Llsd::Real(0.25)),
                ("ambient", reals(&[0.9, 0.8, 0.7])),
            ]),
        );
        assert!(close(top_level.haze_density, 0.25));
        assert!(close(top_level.ambient.green(), 0.8));

        // With neither, the built-in default — not zero.
        let bare = sky_settings_from_llsd("Bare", &llsd_map(vec![]));
        assert!(close(bare.haze_density, default.haze_density));
        assert_eq!(bare.ambient, default.ambient);
        assert_eq!(bare.blue_horizon, default.blue_horizon);
        assert!(close(bare.density_multiplier, default.density_multiplier));
    }

    /// A sky frame that carries no density profiles decodes to the reference's
    /// built-in ones rather than to empty lists. What is decoded here is what
    /// gets *sent* again, and the reference throws away a sky whose profiles are
    /// empty — so the fallback is what keeps a hand-written or legacy frame
    /// round-trippable.
    #[test]
    fn absent_density_profiles_fall_back_to_the_reference_defaults() {
        let bare = sky_settings_from_llsd("Bare", &llsd_map(vec![]));
        assert!(!bare.rayleigh_config.is_empty());
        assert!(!bare.mie_config.is_empty());
        assert!(!bare.absorption_config.is_empty());
        // An explicitly empty profile array is treated the same as an absent one.
        let empty = sky_settings_from_llsd(
            "Empty",
            &llsd_map(vec![("rayleigh_config", Llsd::Array(Vec::new()))]),
        );
        assert_eq!(empty.rayleigh_config, bare.rayleigh_config);
    }

    /// A water frame reads its own members and defaults the rest to zero — it
    /// has no legacy fallback layer, so what the asset does not say is `0.0` and
    /// a nil texture id is the "use the viewer default" sentinel.
    #[test]
    fn a_water_frame_reads_its_members_and_zeroes_the_rest() {
        let water = water_settings_from_llsd(
            "Calm",
            &llsd_map(vec![
                ("water_fog_density", Llsd::Real(4.0)),
                ("water_fog_color", reals(&[0.0, 0.25, 0.5])),
                ("wave1_direction", reals(&[1.05, -0.42])),
                ("normal_map", Llsd::Uuid(uuid::Uuid::nil())),
            ]),
        );
        assert_eq!(water.name, "Calm");
        assert!(close(water.water_fog_density, 4.0));
        assert!(close(water.water_fog_color.blue(), 0.5));
        let [wave1_x, wave1_y] = water.wave1_direction;
        assert!(close(wave1_x, 1.05));
        assert!(close(wave1_y, -0.42));
        assert_eq!(water.normal_map, None);
        // What the asset did not say is zero, not a default.
        assert!(close(water.blur_multiplier, 0.0));
        let [wave2_x, wave2_y] = water.wave2_direction;
        assert!(close(wave2_x, 0.0));
        assert!(close(wave2_y, 0.0));
    }

    /// The `day_names` member arrives in two shapes — a string naming the whole
    /// cycle, or an array naming each track — and anything else means the grid
    /// published an inline cycle with no names at all.
    #[test]
    fn day_names_decode_in_both_wire_shapes() -> Result<(), TestError> {
        assert_eq!(
            day_names_from_llsd(Some(&Llsd::String("Sunny Day".to_owned()))),
            DayNames::Cycle("Sunny Day".to_owned())
        );
        let tracks = day_names_from_llsd(Some(&Llsd::Array(vec![
            Llsd::String("Water".to_owned()),
            Llsd::String("Ground".to_owned()),
        ])));
        let DayNames::Tracks(names) = tracks else {
            return Err(format!("an array of names decoded as {tracks:?}").into());
        };
        assert_eq!(names.first().map(String::as_str), Some("Water"));
        assert_eq!(names.get(1).map(String::as_str), Some("Ground"));
        // The tracks the grid did not name stay empty.
        assert_eq!(names.get(2).map(String::as_str), Some(""));
        assert_eq!(day_names_from_llsd(None), DayNames::Unnamed);
        assert_eq!(
            day_names_from_llsd(Some(&Llsd::Integer(3))),
            DayNames::Unnamed
        );
        Ok(())
    }

    /// The bytes an EEP settings asset is served as decode back to the frame
    /// they were written from, for each of the three kinds, and a payload that
    /// is not LLSD at all — or is LLSD of no settings kind — is not an asset.
    #[test]
    fn settings_asset_bytes_round_trip_and_reject_non_assets() -> Result<(), TestError> {
        let sky = SkySettings::legacy_windlight_default("Noon");
        let bytes = environment_asset_to_bytes(&EnvironmentAsset::Sky(Box::new(sky.clone())));
        match environment_asset_from_bytes("Noon", &bytes).ok_or("a sky asset")? {
            EnvironmentAsset::Sky(decoded) => assert_eq!(*decoded, sky),
            other => return Err(format!("sky bytes decoded as {other:?}").into()),
        }

        let water = WaterSettings::legacy_default("Calm");
        let bytes = environment_asset_to_bytes(&EnvironmentAsset::Water(water.clone()));
        match environment_asset_from_bytes("Calm", &bytes).ok_or("a water asset")? {
            EnvironmentAsset::Water(decoded) => assert_eq!(decoded, water),
            other => return Err(format!("water bytes decoded as {other:?}").into()),
        }

        // Neither LLSD nor a settings kind: not an asset either way.
        assert!(environment_asset_from_bytes("X", b"not llsd at all").is_none());
        assert!(environment_asset_from_bytes("X", &[]).is_none());
        let not_settings = sl_wire::to_llsd_serialized(
            &llsd_map(vec![("type", Llsd::String("material".to_owned()))]),
            sl_wire::LlsdEncoding::Notation,
        );
        assert!(environment_asset_from_bytes("X", &not_settings).is_none());
        Ok(())
    }
}

/// Builds [`RegionLimits`] from a `RegionInfo` message's region-info blocks. The
/// 64-bit flags come from the optional `RegionInfo3` block, and the chat / combat
/// settings from the optional `RegionInfo5` / `CombatSettings` blocks (all absent
/// on OpenSim and older grids).
pub(crate) fn region_limits(
    message: &sl_wire::messages::RegionInfo,
) -> Result<RegionLimits, sl_wire::WireError> {
    let info = &message.region_info;
    let info2 = &message.region_info2;
    // Prefer the 32-bit agent cap; fall back to the legacy 8-bit field when the
    // grid leaves the wider one at zero.
    let max_agents = if info2.max_agents32 == 0 {
        u32::from(info.max_agents)
    } else {
        info2.max_agents32
    };
    let region_flags_extended = message
        .region_info3
        .first()
        .map(|i3| RegionFlags::from_bits(i3.region_flags_extended));
    let chat_settings = message
        .region_info5
        .first()
        .map(|info5| RegionChatSettings {
            whisper_range: info5.chat_whisper_range,
            normal_range: info5.chat_normal_range,
            shout_range: info5.chat_shout_range,
            whisper_offset: info5.chat_whisper_offset,
            normal_offset: info5.chat_normal_offset,
            shout_offset: info5.chat_shout_offset,
            flags: info5.chat_flags,
        });
    let combat_settings = message
        .combat_settings
        .first()
        .map(|combat| RegionCombatSettings {
            flags: combat.combat_flags,
            on_death: combat.on_death,
            damage_throttle: combat.damage_throttle,
            regeneration_rate: combat.regeneration_rate,
            invulnerability_time: combat.invulnerabily_time,
            damage_limit: combat.damage_limit,
        });
    Ok(RegionLimits {
        sim_name: sl_wire::region_name_from_wire("SimName", &trimmed_string(&info.sim_name))?,
        max_agents,
        legacy_max_agents: info.max_agents,
        product_sku: trimmed_string(&info2.product_sku),
        product_name: trimmed_string(&info2.product_name),
        hard_max_agents: info2.hard_max_agents,
        hard_max_objects: info2.hard_max_objects,
        region_flags: RegionFlags::from_legacy(info.region_flags),
        region_flags_extended,
        maturity: Maturity::from_sim_access(info.sim_access),
        estate_id: info.estate_id,
        parent_estate_id: info.parent_estate_id,
        water_height: info.water_height,
        billable_factor: info.billable_factor,
        object_bonus_factor: info.object_bonus_factor,
        terrain_raise_limit: info.terrain_raise_limit,
        terrain_lower_limit: info.terrain_lower_limit,
        price_per_meter: crate::types::linden_from_wire("PricePerMeter", info.price_per_meter)?,
        redirect_grid_x: info.redirect_grid_x,
        redirect_grid_y: info.redirect_grid_y,
        use_estate_sun: info.use_estate_sun,
        sun_hour: info.sun_hour,
        chat_settings,
        combat_settings,
    })
}

/// Builds a [`MoneyBalance`] from a `MoneyBalanceReply`. The optional
/// `TransactionInfo` block is all-zero for a plain balance poll; it is surfaced
/// only when it describes a real transaction (non-zero type).
pub(crate) fn money_balance(
    reply: &sl_wire::messages::MoneyBalanceReply,
) -> Result<MoneyBalance, sl_wire::WireError> {
    use crate::types::{land_area_from_wire, linden_from_wire};
    let data = &reply.money_data;
    let info = &reply.transaction_info;
    let transaction = if info.transaction_type == 0 {
        None
    } else {
        Some(MoneyTransaction {
            transaction_type: info.transaction_type,
            source: crate::types::owner_key_from_wire(info.source_id, info.is_source_group),
            dest: crate::types::owner_key_from_wire(info.dest_id, info.is_dest_group),
            amount: linden_from_wire("Amount", info.amount)?,
            item_description: trimmed_string(&info.item_description),
        })
    };
    Ok(MoneyBalance {
        agent_id: AgentKey::from(data.agent_id),
        transaction_id: data.transaction_id,
        success: data.transaction_success,
        balance: linden_from_wire("MoneyBalance", data.money_balance)?,
        square_meters_credit: land_area_from_wire("SquareMetersCredit", data.square_meters_credit)?,
        square_meters_committed: land_area_from_wire(
            "SquareMetersCommitted",
            data.square_meters_committed,
        )?,
        description: trimmed_string(&data.description),
        transaction,
    })
}

/// Builds an [`AvatarAppearance`] from an `AvatarAppearance` message: decodes the
/// per-avatar `TextureEntry` (the baked-texture ids) and collects the visual
/// params and optional appearance/hover/attachment blocks.
pub(crate) fn avatar_appearance(message: &sl_wire::messages::AvatarAppearance) -> AvatarAppearance {
    let texture_entry =
        appearance::decode_texture_entry(&message.object_data.texture_entry, avatar_texture::COUNT);
    let visual_params = message
        .visual_param
        .iter()
        .map(|block| block.param_value)
        .collect();
    let appearance_block = message.appearance_data.first();
    let attachments = message
        .attachment_block
        .iter()
        .map(|block| AvatarAttachment {
            id: ObjectKey::from(block.id),
            attachment_point: block.attachment_point,
        })
        .collect();
    AvatarAppearance {
        avatar_id: AgentKey::from(message.sender.id),
        is_trial: message.sender.is_trial,
        texture_entry,
        visual_params,
        appearance_version: appearance_block.map(|block| block.appearance_version),
        cof_version: appearance_block.map(|block| block.cof_version),
        appearance_flags: appearance_block.map(|block| block.flags),
        hover_height: message
            .appearance_hover
            .first()
            .map(|block| block.hover_height.clone()),
        attachments,
    }
}

/// Builds the [`PlayingAnimation`] list from an `AvatarAnimation` message. The
/// `AnimationSourceList` is positionally correlated with the `AnimationList`
/// (entry `i`'s source is `AnimationSourceList[i]`, when present), matching the
/// reference viewer's `process_avatar_animation`.
pub(crate) fn avatar_animations(
    message: &sl_wire::messages::AvatarAnimation,
) -> Vec<PlayingAnimation> {
    message
        .animation_list
        .iter()
        .enumerate()
        .map(|(index, block)| PlayingAnimation {
            anim_id: block.anim_id,
            sequence_id: block.anim_sequence_id,
            source_id: message
                .animation_source_list
                .get(index)
                .map(|source| ObjectKey::from(source.object_id)),
        })
        .collect()
}

/// Builds an [`Event::ServerAppearanceUpdate`] from the LLSD reply to an
/// `UpdateAvatarAppearance` POST (`{ success, error?, expected? }`).
pub(crate) fn server_appearance_update_from_llsd(body: &Llsd) -> Event {
    Event::ServerAppearanceUpdate {
        success: body.get("success").and_then(Llsd::as_bool).unwrap_or(false),
        error: body
            .get("error")
            .and_then(Llsd::as_str)
            .map(ToOwned::to_owned),
        expected_cof_version: body.get("expected").and_then(Llsd::as_i32),
    }
}

/// Builds an [`Event::CofVersionIncremented`] from the LLSD reply to an
/// `IncrementCOFVersion` GET (`{ version }`); a reply without an integer
/// version — including the undefined body a failed request is delivered as —
/// carries none.
pub(crate) fn cof_version_increment_from_llsd(body: &Llsd) -> Event {
    Event::CofVersionIncremented {
        version: body.get("version").and_then(Llsd::as_i32),
    }
}

/// Builds [`EconomyData`] from an `EconomyData` message's info block.
///
/// The L$ price fields and the Land Impact capacity/count fields are decoded at
/// the codec boundary ([`linden_from_wire`](crate::types::linden_from_wire) /
/// [`land_impact_from_wire`](crate::types::land_impact_from_wire)); a negative
/// value (which a conforming simulator never sends) rejects the whole message
/// with [`WireError::ValueOutOfRange`].
pub(crate) fn economy_data(
    data: &sl_wire::messages::EconomyData,
) -> Result<EconomyData, sl_wire::WireError> {
    use crate::types::{land_impact_from_wire, linden_from_wire};
    let info = &data.info;
    Ok(EconomyData {
        object_capacity: land_impact_from_wire("ObjectCapacity", info.object_capacity)?,
        object_count: land_impact_from_wire("ObjectCount", info.object_count)?,
        price_energy_unit: linden_from_wire("PriceEnergyUnit", info.price_energy_unit)?,
        price_object_claim: linden_from_wire("PriceObjectClaim", info.price_object_claim)?,
        price_public_object_decay: linden_from_wire(
            "PricePublicObjectDecay",
            info.price_public_object_decay,
        )?,
        price_public_object_delete: linden_from_wire(
            "PricePublicObjectDelete",
            info.price_public_object_delete,
        )?,
        price_parcel_claim: linden_from_wire("PriceParcelClaim", info.price_parcel_claim)?,
        price_parcel_claim_factor: info.price_parcel_claim_factor,
        price_upload: linden_from_wire("PriceUpload", info.price_upload)?,
        price_rent_light: linden_from_wire("PriceRentLight", info.price_rent_light)?,
        teleport_min_price: linden_from_wire("TeleportMinPrice", info.teleport_min_price)?,
        teleport_price_exponent: info.teleport_price_exponent,
        energy_efficiency: info.energy_efficiency,
        price_object_rent: info.price_object_rent,
        price_object_scale_factor: info.price_object_scale_factor,
        price_parcel_rent: linden_from_wire("PriceParcelRent", info.price_parcel_rent)?,
        price_group_create: crate::types::unpriced_linden_from_wire(info.price_group_create),
    })
}

/// Builds a [`ParcelInfo`] from a `ParcelProperties` message. The `ParcelData`
/// block carries the bulk of the fields; the three trailing single blocks add
/// the age-verification, access-override and environment-override settings. The
/// `SeeAVs`/`AnyAVSounds`/`GroupAVSounds` booleans are only sent over the CAPS
/// LLSD form, so they are `None` here (see `parcel_info_from_llsd`).
pub(crate) fn parcel_info(msg: &ParcelProperties) -> Result<ParcelInfo, sl_wire::WireError> {
    let data = &msg.parcel_data;
    Ok(ParcelInfo {
        sequence_id: data.sequence_id,
        request_result: ParcelRequestResult::from_i32(data.request_result),
        snap_selection: data.snap_selection,
        self_count: data.self_count,
        other_count: data.other_count,
        public_count: data.public_count,
        local_id: RegionLocalParcelId(data.local_id),
        owner: crate::types::owner_key_from_wire(data.owner_id, data.is_group_owned),
        group: crate::types::group_from_wire(data.group_id),
        auction_id: data.auction_id,
        claim_date: data.claim_date,
        claim_price: crate::types::linden_from_wire("ClaimPrice", data.claim_price)?,
        rent_price: crate::types::linden_from_wire("RentPrice", data.rent_price)?,
        aabb_min: RegionCoordinates::new(data.aabb_min.x, data.aabb_min.y, data.aabb_min.z),
        aabb_max: RegionCoordinates::new(data.aabb_max.x, data.aabb_max.y, data.aabb_max.z),
        area: crate::types::land_area_from_wire("Area", data.area)?,
        bitmap: data.bitmap.clone(),
        status: ParcelStatus::from_i32(i32::from(data.status)),
        category: ParcelCategory::from_u8(data.category),
        max_prims: data.max_prims,
        sim_wide_max_prims: data.sim_wide_max_prims,
        sim_wide_total_prims: data.sim_wide_total_prims,
        total_prims: data.total_prims,
        owner_prims: data.owner_prims,
        group_prims: data.group_prims,
        other_prims: data.other_prims,
        selected_prims: data.selected_prims,
        parcel_prim_bonus: data.parcel_prim_bonus,
        other_clean_time: data.other_clean_time,
        raw_parcel_flags: data.parcel_flags,
        sale_price: crate::types::linden_price_from_wire(
            sl_wire::ParcelFlags::from_bits(data.parcel_flags)
                .contains(sl_wire::ParcelFlags::FOR_SALE),
            "SalePrice",
            data.sale_price,
        )?,
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.desc),
        music_url: sl_wire::optional_url_from_wire("MusicURL", &trimmed_string(&data.music_url))?,
        media_url: sl_wire::optional_url_from_wire("MediaURL", &trimmed_string(&data.media_url))?,
        media_id: crate::types::optional_key_from_wire(data.media_id),
        media_auto_scale: data.media_auto_scale != 0,
        auth_buyer_id: crate::types::optional_key_from_wire(data.auth_buyer_id),
        snapshot_id: crate::types::optional_key_from_wire(data.snapshot_id),
        pass_price: crate::types::linden_from_wire("PassPrice", data.pass_price)?,
        pass_hours: data.pass_hours,
        user_location: RegionCoordinates::new(
            data.user_location.x,
            data.user_location.y,
            data.user_location.z,
        ),
        user_look_at: Direction::new(
            data.user_look_at.x,
            data.user_look_at.y,
            data.user_look_at.z,
        ),
        landing_type: LandingType::from_u8(data.landing_type),
        region_push_override: data.region_push_override,
        region_deny_anonymous: data.region_deny_anonymous,
        region_deny_identified: data.region_deny_identified,
        region_deny_transacted: data.region_deny_transacted,
        region_deny_age_unverified: msg.age_verification_block.region_deny_age_unverified,
        region_allow_access_override: msg.region_allow_access_block.region_allow_access_override,
        parcel_environment_version: msg.parcel_environment_block.parcel_environment_version,
        region_allow_environment_override: msg
            .parcel_environment_block
            .region_allow_environment_override,
        see_avs: None,
        any_av_sounds: None,
        group_av_sounds: None,
        media_data: None,
        media_sharing: None,
        obscure_moap: None,
    })
}

/// Builds a [`ChatMessage`] from a `ChatFromSimulator` chat-data block. The
/// `FromName` and `Message` strings carry trailing NUL padding, which is removed.
pub(crate) fn chat_message(data: &ChatFromSimulatorChatDataBlock) -> ChatMessage {
    ChatMessage {
        from_name: trimmed_string(&data.from_name),
        source: ChatSource::from_wire(data.source_type, data.source_id),
        owner_id: crate::types::optional_uuid_from_wire(data.owner_id),
        chat_type: ChatType::from_u8(data.chat_type),
        audible: ChatAudible::from_u8(data.audible),
        position: RegionCoordinates::new(data.position.x, data.position.y, data.position.z),
        message: trimmed_string(&data.message),
    }
}

/// Computes the canonical 1:1 IM session id the viewer uses: the byte-wise XOR
/// of the two agent ids, except an IM to oneself (where the XOR would be nil)
/// uses the agent id directly.
pub(crate) fn compute_im_session_id(agent_id: AgentKey, other: AgentKey) -> Uuid {
    if agent_id == other {
        return agent_id.uuid();
    }
    let mut out = [0u8; 16];
    for (slot, (a, b)) in out.iter_mut().zip(
        agent_id
            .uuid()
            .as_bytes()
            .iter()
            .zip(other.uuid().as_bytes()),
    ) {
        *slot = a ^ b;
    }
    Uuid::from_bytes(out)
}

/// Builds an [`InstantMessage`] from an `ImprovedInstantMessage`'s agent-data and
/// message blocks. The `FromAgentName` and `Message` strings carry trailing NUL
/// padding, which is removed. Shared with the simulator-side [`SimSession`](crate::SimSession),
/// which decodes the same client message.
pub(crate) fn instant_message(
    agent_data: &ImprovedInstantMessageAgentDataBlock,
    block: &ImprovedInstantMessageMessageBlockBlock,
) -> InstantMessage {
    InstantMessage {
        from_agent_id: AgentKey::from(agent_data.agent_id),
        from_agent_name: trimmed_string(&block.from_agent_name),
        to_agent_id: AgentKey::from(block.to_agent_id),
        dialog: ImDialog::from_u8(block.dialog),
        from_group: block.from_group,
        region_id: crate::types::optional_uuid_from_wire(block.region_id),
        position: RegionCoordinates::new(block.position.x, block.position.y, block.position.z),
        offline: block.offline != 0,
        timestamp: crate::types::optional_u32_from_wire(block.timestamp),
        id: block.id,
        parent_estate_id: block.parent_estate_id,
        message: trimmed_string(&block.message),
        binary_bucket: block.binary_bucket.clone(),
    }
}

/// Builds [`AvatarProperties`] from an `AvatarPropertiesReply` properties block.
pub(crate) fn avatar_properties(
    avatar_id: Uuid,
    data: &AvatarPropertiesReplyPropertiesDataBlock,
) -> AvatarProperties {
    AvatarProperties {
        avatar_id: AgentKey::from(avatar_id),
        image_id: TextureKey::from(data.image_id),
        fl_image_id: TextureKey::from(data.fl_image_id),
        // A nil partner id means the avatar has no partner.
        partner_id: (!data.partner_id.is_nil()).then(|| AgentKey::from(data.partner_id)),
        about_text: trimmed_string(&data.about_text),
        fl_about_text: trimmed_string(&data.fl_about_text),
        born_on: trimmed_string(&data.born_on),
        profile_url: trimmed_string(&data.profile_url),
        charter_member: trimmed_string(&data.charter_member),
        flags: data.flags,
        // UDP says nothing of the age or the customer type, and says
        // whether the avatar is online in a flag every reply carries.
        hide_age: None,
        customer_type: None,
        online: Some(data.flags & 0x10 != 0),
    }
}

/// Builds [`AvatarInterests`] from an `AvatarInterestsReply` properties block.
pub(crate) fn avatar_interests(
    avatar_id: Uuid,
    data: &AvatarInterestsReplyPropertiesDataBlock,
) -> AvatarInterests {
    AvatarInterests {
        avatar_id: AgentKey::from(avatar_id),
        want_to_mask: data.want_to_mask,
        want_to_text: trimmed_string(&data.want_to_text),
        skills_mask: data.skills_mask,
        skills_text: trimmed_string(&data.skills_text),
        languages_text: trimmed_string(&data.languages_text),
    }
}

/// Builds an [`AvatarGroupMembership`] from an `AvatarGroupsReply` group entry.
pub(crate) fn avatar_group(data: &AvatarGroupsReplyGroupDataBlock) -> AvatarGroupMembership {
    AvatarGroupMembership {
        group_id: GroupKey::from(data.group_id),
        group_name: trimmed_string(&data.group_name),
        group_title: trimmed_string(&data.group_title),
        group_powers: data.group_powers,
        accept_notices: data.accept_notices,
        group_insignia_id: TextureKey::from(data.group_insignia_id),
    }
}

/// Builds [`PickInfo`] from a `PickInfoReply` data block (#29).
///
/// # Errors
///
/// Returns a [`WireError`](sl_wire::WireError) when the region name is non-empty
/// but invalid.
pub(crate) fn pick_info(data: &PickInfoReplyDataBlock) -> Result<PickInfo, sl_wire::WireError> {
    let [x, y, z] = data.pos_global;
    Ok(PickInfo {
        pick_id: PickKey::from(data.pick_id),
        creator_id: AgentKey::from(data.creator_id),
        top_pick: data.top_pick,
        parcel_id: ParcelKey::from(data.parcel_id),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.desc),
        snapshot_id: crate::types::optional_key_from_wire(data.snapshot_id),
        user: trimmed_string(&data.user),
        original_name: trimmed_string(&data.original_name),
        sim_name: sl_wire::region_name_from_wire("SimName", &trimmed_string(&data.sim_name))?,
        pos_global: GlobalCoordinates::new(x, y, z),
        sort_order: data.sort_order,
        enabled: data.enabled,
    })
}

/// Builds [`ClassifiedInfo`] from a `ClassifiedInfoReply` data block (#29).
pub(crate) fn classified_info(
    data: &ClassifiedInfoReplyDataBlock,
) -> Result<ClassifiedInfo, sl_wire::WireError> {
    let [x, y, z] = data.pos_global;
    Ok(ClassifiedInfo {
        classified_id: ClassifiedKey::from(data.classified_id),
        creator_id: AgentKey::from(data.creator_id),
        creation_date: data.creation_date,
        expiration_date: data.expiration_date,
        category: ClassifiedCategory::from_u32(data.category),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.desc),
        parcel_id: ParcelKey::from(data.parcel_id),
        parent_estate: data.parent_estate,
        snapshot_id: crate::types::optional_key_from_wire(data.snapshot_id),
        sim_name: sl_wire::region_name_from_wire("SimName", &trimmed_string(&data.sim_name))?,
        pos_global: GlobalCoordinates::new(x, y, z),
        parcel_name: trimmed_string(&data.parcel_name),
        classified_flags: data.classified_flags,
        price_for_listing: crate::types::linden_from_wire(
            "PriceForListing",
            data.price_for_listing,
        )?,
    })
}

/// Decodes the login response's `account_level_benefits` blob.
///
/// `None` both when the grid sent no such field — every OpenSim grid — and when
/// what it sent is not a benefits map this build can read. The two are not
/// distinguished here on purpose: a consumer's answer to "no benefits package"
/// is the same either way (fall back to the legacy
/// [`EconomyData`](crate::EconomyData) prices), and the reference viewer draws
/// the same line, refusing a package with a missing field exactly as it refuses
/// an absent one.
pub(crate) fn benefits_of(blob: Option<&sl_wire::Llsd>) -> Option<AccountBenefits> {
    match blob? {
        sl_wire::Llsd::Map(map) => AccountBenefits::from_llsd(map),
        _not_a_map => None,
    }
}

/// Decodes the login response's `premium_packages` blob into the per-package
/// benefits map, empty when the grid sent none.
pub(crate) fn packages_of(
    blob: Option<&sl_wire::Llsd>,
) -> std::collections::BTreeMap<String, AccountBenefits> {
    match blob {
        Some(sl_wire::Llsd::Map(map)) => crate::types::packages_from_llsd(map),
        _absent_or_not_a_map => std::collections::BTreeMap::new(),
    }
}

/// Converts a login [`SkeletonFolder`] into an [`InventoryFolder`].
pub(crate) fn skeleton_folder(folder: &SkeletonFolder) -> InventoryFolder {
    InventoryFolder {
        folder_id: folder.folder_id,
        parent_id: (!folder.parent_id.uuid().is_nil()).then_some(folder.parent_id),
        name: folder.name.clone(),
        folder_type: folder.type_default,
        version: folder.version,
    }
}

/// Builds a [`Friend`] from a login `buddy-list` entry.
pub(crate) fn friend(entry: &sl_wire::BuddyListEntry) -> Friend {
    Friend {
        id: FriendKey::from(entry.buddy_id),
        rights_granted: FriendRights(entry.rights_granted),
        rights_received: FriendRights(entry.rights_has),
    }
}

/// Builds [`ActiveGroup`] from an `AgentDataUpdate` block.
pub(crate) fn active_group(data: &AgentDataUpdateAgentDataBlock) -> ActiveGroup {
    ActiveGroup {
        agent_id: AgentKey::from(data.agent_id),
        first_name: trimmed_string(&data.first_name),
        last_name: trimmed_string(&data.last_name),
        group_title: trimmed_string(&data.group_title),
        active_group_id: crate::types::optional_key_from_wire(data.active_group_id),
        group_powers: data.group_powers,
        group_name: trimmed_string(&data.group_name),
    }
}

/// Builds [`GroupMembership`] from an `AgentGroupDataUpdate` entry.
pub(crate) fn group_membership(
    data: &AgentGroupDataUpdateGroupDataBlock,
) -> Result<GroupMembership, sl_wire::WireError> {
    Ok(GroupMembership {
        group_id: GroupKey::from(data.group_id),
        group_powers: data.group_powers,
        accept_notices: data.accept_notices,
        group_insignia_id: TextureKey::from(data.group_insignia_id),
        contribution: crate::types::land_area_from_wire("Contribution", data.contribution)?,
        group_name: trimmed_string(&data.group_name),
    })
}

/// Builds [`GroupMember`] from a `GroupMembersReply` entry.
pub(crate) fn group_member(
    data: &GroupMembersReplyMemberDataBlock,
) -> Result<GroupMember, sl_wire::WireError> {
    Ok(GroupMember {
        agent_id: AgentKey::from(data.agent_id),
        contribution: crate::types::land_area_from_wire("Contribution", data.contribution)?,
        online_status: trimmed_string(&data.online_status),
        agent_powers: data.agent_powers,
        title: trimmed_string(&data.title),
        is_owner: data.is_owner,
    })
}

/// Builds [`GroupRole`] from a `GroupRoleDataReply` entry.
pub(crate) fn group_role(data: &GroupRoleDataReplyRoleDataBlock) -> GroupRole {
    GroupRole {
        role_id: crate::types::optional_key_from_wire(data.role_id),
        name: trimmed_string(&data.name),
        title: trimmed_string(&data.title),
        description: trimmed_string(&data.description),
        powers: data.powers,
        members: data.members,
    }
}

/// Builds [`GroupTitle`] from a `GroupTitlesReply` entry.
pub(crate) fn group_title(data: &GroupTitlesReplyGroupDataBlock) -> GroupTitle {
    GroupTitle {
        title: trimmed_string(&data.title),
        role_id: crate::types::optional_key_from_wire(data.role_id),
        selected: data.selected,
    }
}

/// Builds [`GroupProfile`] from a `GroupProfileReply` block.
pub(crate) fn group_profile(
    data: &GroupProfileReplyGroupDataBlock,
) -> Result<GroupProfile, sl_wire::WireError> {
    Ok(GroupProfile {
        group_id: GroupKey::from(data.group_id),
        name: trimmed_string(&data.name),
        charter: trimmed_string(&data.charter),
        show_in_list: data.show_in_list,
        member_title: trimmed_string(&data.member_title),
        powers: data.powers_mask,
        insignia_id: crate::types::optional_key_from_wire(data.insignia_id),
        founder_id: AgentKey::from(data.founder_id),
        membership_fee: crate::types::linden_from_wire("MembershipFee", data.membership_fee)?,
        open_enrollment: data.open_enrollment,
        money: data.money,
        member_count: data.group_membership_count,
        role_count: data.group_roles_count,
        allow_publish: data.allow_publish,
        mature_publish: data.mature_publish,
        owner_role: GroupRoleKey::from(data.owner_role),
    })
}

/// Builds [`GroupNotice`] from a `GroupNoticesListReply` entry.
pub(crate) fn group_notice(data: &GroupNoticesListReplyDataBlock) -> GroupNotice {
    GroupNotice {
        notice_id: GroupNoticeKey::from(data.notice_id),
        timestamp: data.timestamp,
        from_name: trimmed_string(&data.from_name),
        subject: trimmed_string(&data.subject),
        has_attachment: data.has_attachment,
        asset_type: data.asset_type,
    }
}

/// Builds [`GroupAccountSummary`] from a `GroupAccountSummaryReply`.
pub(crate) fn group_account_summary(
    reply: &GroupAccountSummaryReply,
) -> Result<GroupAccountSummary, sl_wire::WireError> {
    use crate::types::{LindenBalance, linden_from_wire};
    let money = &reply.money_data;
    Ok(GroupAccountSummary {
        group_id: GroupKey::from(reply.agent_data.group_id),
        request_id: money.request_id,
        interval_days: money.interval_days,
        current_interval: money.current_interval,
        start_date: trimmed_string(&money.start_date),
        balance: LindenBalance::from_i32(money.balance),
        total_credits: linden_from_wire("TotalCredits", money.total_credits)?,
        total_debits: linden_from_wire("TotalDebits", money.total_debits)?,
        object_tax_current: linden_from_wire("ObjectTaxCurrent", money.object_tax_current)?,
        light_tax_current: linden_from_wire("LightTaxCurrent", money.light_tax_current)?,
        land_tax_current: linden_from_wire("LandTaxCurrent", money.land_tax_current)?,
        group_tax_current: linden_from_wire("GroupTaxCurrent", money.group_tax_current)?,
        parcel_dir_fee_current: linden_from_wire(
            "ParcelDirFeeCurrent",
            money.parcel_dir_fee_current,
        )?,
        object_tax_estimate: linden_from_wire("ObjectTaxEstimate", money.object_tax_estimate)?,
        light_tax_estimate: linden_from_wire("LightTaxEstimate", money.light_tax_estimate)?,
        land_tax_estimate: linden_from_wire("LandTaxEstimate", money.land_tax_estimate)?,
        group_tax_estimate: linden_from_wire("GroupTaxEstimate", money.group_tax_estimate)?,
        parcel_dir_fee_estimate: linden_from_wire(
            "ParcelDirFeeEstimate",
            money.parcel_dir_fee_estimate,
        )?,
        non_exempt_members: money.non_exempt_members,
        last_tax_date: trimmed_string(&money.last_tax_date),
        tax_date: trimmed_string(&money.tax_date),
    })
}

/// Builds [`GroupAccountDetails`] from a `GroupAccountDetailsReply`.
pub(crate) fn group_account_details(reply: &GroupAccountDetailsReply) -> GroupAccountDetails {
    let money = &reply.money_data;
    GroupAccountDetails {
        group_id: GroupKey::from(reply.agent_data.group_id),
        request_id: money.request_id,
        interval_days: money.interval_days,
        current_interval: money.current_interval,
        start_date: trimmed_string(&money.start_date),
        entries: reply
            .history_data
            .iter()
            .map(|entry| GroupAccountDetailsEntry {
                description: trimmed_string(&entry.description),
                amount: crate::types::LindenBalance::from_i32(entry.amount),
            })
            .collect(),
    }
}

/// Builds [`GroupAccountTransactions`] from a `GroupAccountTransactionsReply`.
pub(crate) fn group_account_transactions(
    reply: &GroupAccountTransactionsReply,
) -> GroupAccountTransactions {
    let money = &reply.money_data;
    GroupAccountTransactions {
        group_id: GroupKey::from(reply.agent_data.group_id),
        request_id: money.request_id,
        interval_days: money.interval_days,
        current_interval: money.current_interval,
        start_date: trimmed_string(&money.start_date),
        entries: reply
            .history_data
            .iter()
            .map(|entry| GroupAccountTransaction {
                time: trimmed_string(&entry.time),
                user: trimmed_string(&entry.user),
                transaction_type: entry.r#type,
                item: trimmed_string(&entry.item),
                amount: crate::types::LindenBalance::from_i32(entry.amount),
            })
            .collect(),
    }
}

/// Builds [`GroupActiveProposalItem`] from a `GroupActiveProposalItemReply`
/// proposal entry.
pub(crate) fn group_active_proposal_item(
    data: &GroupActiveProposalItemReplyProposalDataBlock,
) -> GroupActiveProposalItem {
    GroupActiveProposalItem {
        vote_id: ProposalVoteId::from(data.vote_id),
        vote_initiator: AgentKey::from(data.vote_initiator),
        terse_date_id: trimmed_string(&data.terse_date_id),
        start_date_time: trimmed_string(&data.start_date_time),
        end_date_time: trimmed_string(&data.end_date_time),
        already_voted: data.already_voted,
        vote_cast: trimmed_string(&data.vote_cast),
        majority: data.majority,
        quorum: data.quorum,
        proposal_text: trimmed_string(&data.proposal_text),
    }
}

/// Builds [`GroupVoteHistoryItem`] from a `GroupVoteHistoryItemReply` (its single
/// history item plus the per-candidate tallies).
pub(crate) fn group_vote_history_item(reply: &GroupVoteHistoryItemReply) -> GroupVoteHistoryItem {
    let item = &reply.history_item_data;
    GroupVoteHistoryItem {
        vote_id: ProposalVoteId::from(item.vote_id),
        terse_date_id: trimmed_string(&item.terse_date_id),
        start_date_time: trimmed_string(&item.start_date_time),
        end_date_time: trimmed_string(&item.end_date_time),
        vote_initiator: AgentKey::from(item.vote_initiator),
        vote_type: trimmed_string(&item.vote_type),
        vote_result: trimmed_string(&item.vote_result),
        majority: item.majority,
        quorum: item.quorum,
        proposal_text: trimmed_string(&item.proposal_text),
        votes: reply
            .vote_item
            .iter()
            .map(|vote| GroupVote {
                candidate_id: ProposalCandidateId::from(vote.candidate_id),
                vote_cast: trimmed_string(&vote.vote_cast),
                num_votes: vote.num_votes,
            })
            .collect(),
    }
}

/// Builds a [`ScriptDialog`] value from a `ScriptDialog` message.
pub(crate) fn script_dialog(message: &sl_wire::messages::ScriptDialog) -> ScriptDialog {
    let data = &message.data;
    ScriptDialog {
        object_id: ObjectKey::from(data.object_id),
        object_name: trimmed_string(&data.object_name),
        owner_first_name: trimmed_string(&data.first_name),
        owner_last_name: trimmed_string(&data.last_name),
        owner_id: crate::types::optional_uuid_from_wire(
            message
                .owner_data
                .first()
                .map_or_else(Uuid::nil, |owner| owner.owner_id),
        ),
        message: trimmed_string(&data.message),
        chat_channel: ChatChannel(data.chat_channel),
        image_id: TextureKey::from(data.image_id),
        buttons: message
            .buttons
            .iter()
            .map(|button| trimmed_string(&button.button_label))
            .collect(),
    }
}

/// Builds a [`ScriptPermissionRequest`] value from a `ScriptQuestion` message.
pub(crate) fn script_permission_request(
    message: &sl_wire::messages::ScriptQuestion,
) -> ScriptPermissionRequest {
    let data = &message.data;
    ScriptPermissionRequest {
        task_id: ObjectKey::from(data.task_id),
        item_id: InventoryKey::from(data.item_id),
        object_name: trimmed_string(&data.object_name),
        object_owner: trimmed_string(&data.object_owner),
        experience_id: {
            // A nil `experience_id` means the request is not under an experience.
            let raw = message.experience.experience_id;
            (!raw.is_nil()).then(|| ExperienceKey::from(raw))
        },
        permissions: ScriptPermissions(data.questions),
    }
}

/// Builds an [`InventoryFolder`] from an `InventoryDescendents` folder entry.
/// Such entries carry no per-folder version, so it is reported as `0`.
pub(crate) fn inventory_folder(data: &InventoryDescendentsFolderDataBlock) -> InventoryFolder {
    InventoryFolder {
        folder_id: InventoryFolderKey::from(data.folder_id),
        parent_id: crate::types::optional_key_from_wire(data.parent_id),
        name: trimmed_string(&data.name),
        folder_type: data.r#type,
        version: 0,
    }
}

/// The LL "CRC" of a UUID: its 16 bytes read as four little-endian `u32`s,
/// summed (wrapping). A faithful port of `LLUUID::getCRC32`.
pub(crate) fn uuid_crc(id: Uuid) -> u32 {
    id.as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .fold(0_u32, |acc, &[b0, b1, b2, b3]| {
            let word = u32::from(b0)
                | (u32::from(b1) << 8)
                | (u32::from(b2) << 16)
                | (u32::from(b3) << 24);
            acc.wrapping_add(word)
        })
}

/// The LL inventory-item "CRC" (a checksum, not a true CRC) carried in
/// `UpdateInventoryItem`/`BulkUpdateInventory`/`UpdateTaskInventory`, a faithful
/// port of `LLInventoryItem::getCRC32` (with `LLPermissions::getCRC32` and
/// `LLSaleInfo::getCRC32`). The simulator uses it to detect a no-op update; an
/// `i8` asset/inventory type is sign-extended to `u32` as in the C++ promotion.
///
/// `parent_id` is the item's parent as it appears on the wire — the agent folder
/// for an agent-inventory update, but the **object's id** when the item is being
/// dropped into that object's task inventory (the viewer sets the sliced item's
/// parent to the object id, and the checksum folds `mParentUUID` in).
pub(crate) fn inventory_item_crc(
    item: &InventoryItem,
    parent_id: Uuid,
) -> Result<u32, sl_wire::WireError> {
    let (owner_id, group_id) = crate::types::object_owner_to_wire(item.owner, item.group);
    let permissions_crc = uuid_crc(item.creator_id.uuid())
        .wrapping_add(uuid_crc(owner_id))
        .wrapping_add(uuid_crc(item.last_owner_id))
        .wrapping_add(uuid_crc(group_id))
        .wrapping_add(
            item.permissions
                .base
                .bits()
                .wrapping_add(item.permissions.owner.bits())
                .wrapping_add(item.permissions.everyone.bits())
                .wrapping_add(item.permissions.group.bits()),
        );
    let sale_info_crc = crate::types::linden_price_to_wire("SalePrice", item.sale_price.as_ref())?
        .cast_unsigned()
        .wrapping_add(u32::from(item.sale_type).wrapping_mul(0x0707_3096));
    Ok(uuid_crc(item.item_id.uuid())
        .wrapping_add(uuid_crc(parent_id))
        .wrapping_add(permissions_crc)
        .wrapping_add(uuid_crc(item.asset_id))
        .wrapping_add(i32::from(item.item_type).cast_unsigned())
        .wrapping_add(i32::from(item.inv_type).cast_unsigned())
        .wrapping_add(item.flags)
        .wrapping_add(sale_info_crc)
        .wrapping_add(item.creation_date.cast_unsigned()))
    // The thumbnail UUID (nil here) contributes 0 and is omitted.
}

impl RestoreItem {
    /// Builds a [`RestoreItem`] that drops the agent-inventory `item` into the
    /// task inventory of the object `object_id`
    /// ([`Command::UpdateTaskInventory`](crate::Command::UpdateTaskInventory)).
    ///
    /// Mirrors the viewer: the item is sliced with its **parent set to the object
    /// id** (`mID`), so the wire `folder_id` is the object id and the item's
    /// checksum ([`crc`](Self::crc)) is **computed internally** over that parent
    /// (plus the asset id and last-owner id a hand-built [`RestoreItem`] omits).
    /// Second Life validates the checksum and silently ignores a drop whose value
    /// is wrong, so this is the correct way to construct the drop — a caller need
    /// never compute or even see the checksum. (OpenSim validates neither, and
    /// resolves the item by id from the agent's inventory regardless.)
    ///
    /// `transaction_id` correlates the operation (pass a fresh id).
    ///
    /// # Errors
    ///
    /// Returns [`sl_wire::WireError`] if the item's L$ sale price does not encode.
    pub fn for_task_drop(
        item: &InventoryItem,
        object_id: ObjectKey,
        transaction_id: Uuid,
    ) -> Result<Self, sl_wire::WireError> {
        Ok(Self {
            item_id: item.item_id,
            // The dropped item's parent on the wire is the target object, not the
            // agent folder it came from — both the `folder_id` field and the CRC.
            folder_id: InventoryFolderKey::from(object_id.uuid()),
            creator_id: item.creator_id,
            owner: item.owner,
            group: item.group,
            permissions: item.permissions,
            transaction_id,
            asset_type: item.item_type,
            inv_type: item.inv_type,
            flags: item.flags,
            sale_type: SaleType::from_code(item.sale_type),
            sale_price: item.sale_price.clone(),
            name: item.name.clone(),
            description: item.description.clone(),
            creation_date: item.creation_date,
            crc: inventory_item_crc(item, object_id.uuid())?,
        })
    }

    /// Builds a [`RestoreItem`] that writes an **existing task-inventory item**
    /// back to the object it already lives in
    /// ([`Command::UpdateTaskInventory`](crate::Command::UpdateTaskInventory)),
    /// optionally renaming / re-describing it — the viewer's object-Contents
    /// **rename** (`LLTaskInvFVBridge::renameItem`, which re-sends the modified
    /// item with `TASK_INVENTORY_ITEM_KEY`).
    ///
    /// The item is reconstructed from the [`TaskInventoryItem`] the contents
    /// listing yielded, parented to its holding object
    /// ([`parent_task`](crate::TaskInventoryItem::parent_task)), and its checksum
    /// ([`crc`](Self::crc)) recomputed internally exactly as
    /// [`for_task_drop`](Self::for_task_drop) does. `name` / `description`
    /// override the item's current values when `Some`; `None` keeps them. Because
    /// the name and description are **not** folded into the checksum
    /// (`LLInventoryItem::getCRC32` omits them), a rename never invalidates it.
    ///
    /// `transaction_id` correlates the operation (pass a fresh id).
    ///
    /// # Errors
    ///
    /// Returns [`sl_wire::WireError`] if the item's L$ sale price does not encode.
    pub fn from_task_item(
        item: &TaskInventoryItem,
        name: Option<&str>,
        description: Option<&str>,
        transaction_id: Uuid,
    ) -> Result<Self, sl_wire::WireError> {
        // A no-sale item carries no price; a for-sale one folds its L$ into the
        // checksum, so mirror the task item's sale type ↔ price pairing.
        let sale_price = match item.sale_type {
            SaleType::NotForSale => None,
            _sold => Some(item.sale_price.clone()),
        };
        let inventory = InventoryItem {
            item_id: item.item_id,
            // Overwritten by `for_task_drop` to the object id; the CRC uses that.
            folder_id: InventoryFolderKey::from(item.parent_task.uuid()),
            name: name.map_or_else(|| item.name.clone(), String::from),
            description: description.map_or_else(|| item.description.clone(), String::from),
            asset_id: item.asset_id.map_or_else(Uuid::nil, |asset| asset.uuid()),
            item_type: i8::try_from(item.asset_type.to_code()).unwrap_or(0),
            inv_type: i8::try_from(item.inv_type.to_code()).unwrap_or(0),
            flags: item.flags,
            sale_type: item.sale_type.to_code(),
            sale_price,
            creation_date: item.creation_date,
            owner: item.owner,
            last_owner_id: item.last_owner_id.uuid(),
            creator_id: item.creator_id,
            group: item.group,
            permissions: item.permissions,
        };
        Self::for_task_drop(&inventory, item.parent_task, transaction_id)
    }

    /// Builds a [`RestoreItem`] for a **brand-new default script** to rez directly
    /// into the object `object_id` ([`Command::RezScript`](crate::Command::RezScript)) —
    /// the viewer's object-Contents "New Script".
    ///
    /// Mirrors `LLPanelContents::onClickNewScript`: a script item with a **null id
    /// and null asset** (the simulator allocates both and fills a compilable
    /// default body), parented to the object, created and owned by `creator`, with
    /// full owner permissions. The item's checksum ([`crc`](Self::crc)) is
    /// computed internally over these known fields, exactly as the viewer's
    /// `packMessage` does (Second Life validates it). Unlike
    /// [`for_task_drop`](Self::for_task_drop) this needs no source
    /// [`InventoryItem`] — the script does not exist in agent inventory.
    #[must_use]
    pub fn new_script(
        creator: AgentKey,
        object_id: ObjectKey,
        name: &str,
        transaction_id: Uuid,
    ) -> Self {
        let permissions = Permissions5 {
            base: Permissions::ALL,
            owner: Permissions::ALL,
            group: Permissions::empty(),
            everyone: Permissions::empty(),
            next_owner: Permissions::ALL,
        };
        let asset_type = i8::try_from(AssetType::ScriptText.to_code()).unwrap_or(10);
        let inv_type = i8::try_from(InventoryType::Script.to_code()).unwrap_or(10);
        // `LLInventoryItem::getCRC32` over the (mostly null) fields: item id and
        // asset id are nil (→ 0), the parent is the object, last-owner and group
        // are nil, sale/flags/creation are 0. Permission masks fold base+owner+
        // everyone+group (not next-owner).
        let permissions_crc = uuid_crc(creator.uuid())
            .wrapping_add(uuid_crc(creator.uuid()))
            .wrapping_add(
                permissions
                    .base
                    .bits()
                    .wrapping_add(permissions.owner.bits())
                    .wrapping_add(permissions.everyone.bits())
                    .wrapping_add(permissions.group.bits()),
            );
        let crc = uuid_crc(object_id.uuid())
            .wrapping_add(permissions_crc)
            .wrapping_add(i32::from(asset_type).cast_unsigned())
            .wrapping_add(i32::from(inv_type).cast_unsigned());
        Self {
            item_id: InventoryKey::from(Uuid::nil()),
            // Parent is the target object, as the viewer sets it.
            folder_id: InventoryFolderKey::from(object_id.uuid()),
            creator_id: creator,
            owner: sl_types::key::OwnerKey::Agent(creator),
            group: None,
            permissions,
            transaction_id,
            asset_type,
            inv_type,
            flags: 0,
            sale_type: SaleType::NotForSale,
            sale_price: None,
            name: name.to_owned(),
            description: String::new(),
            creation_date: 0,
            crc,
        }
    }
}

/// Builds an [`InventoryItem`] from an `InventoryDescendents` item entry.
pub(crate) fn inventory_item(
    data: &InventoryDescendentsItemDataBlock,
) -> Result<InventoryItem, sl_wire::WireError> {
    Ok(InventoryItem {
        item_id: InventoryKey::from(data.item_id),
        folder_id: InventoryFolderKey::from(data.folder_id),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.description),
        asset_id: data.asset_id,
        item_type: data.r#type,
        inv_type: data.inv_type,
        flags: data.flags,
        sale_type: data.sale_type,
        sale_price: crate::types::linden_price_from_wire(
            data.sale_type != 0,
            "SalePrice",
            data.sale_price,
        )?,
        creation_date: data.creation_date,
        owner: crate::types::inventory_owner_from_wire(
            data.owner_id,
            data.group_id,
            data.group_owned,
        ),
        // The legacy UDP descendents reply carries no previous-owner id.
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(data.creator_id),
        group: crate::types::group_from_wire(data.group_id),
        permissions: Permissions5 {
            base: Permissions::from_bits(data.base_mask),
            owner: Permissions::from_bits(data.owner_mask),
            group: Permissions::from_bits(data.group_mask),
            everyone: Permissions::from_bits(data.everyone_mask),
            next_owner: Permissions::from_bits(data.next_owner_mask),
        },
    })
}

/// Builds an [`InventoryItem`] from an `UpdateCreateInventoryItem` entry (the
/// reply to a `CreateInventoryItem`, carrying the new asset id).
pub(crate) fn inventory_item_from_create(
    data: &UpdateCreateInventoryItemInventoryDataBlock,
) -> Result<InventoryItem, sl_wire::WireError> {
    Ok(InventoryItem {
        item_id: InventoryKey::from(data.item_id),
        folder_id: InventoryFolderKey::from(data.folder_id),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.description),
        asset_id: data.asset_id,
        item_type: data.r#type,
        inv_type: data.inv_type,
        flags: data.flags,
        sale_type: data.sale_type,
        sale_price: crate::types::linden_price_from_wire(
            data.sale_type != 0,
            "SalePrice",
            data.sale_price,
        )?,
        creation_date: data.creation_date,
        owner: crate::types::inventory_owner_from_wire(
            data.owner_id,
            data.group_id,
            data.group_owned,
        ),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(data.creator_id),
        group: crate::types::group_from_wire(data.group_id),
        permissions: Permissions5 {
            base: Permissions::from_bits(data.base_mask),
            owner: Permissions::from_bits(data.owner_mask),
            group: Permissions::from_bits(data.group_mask),
            everyone: Permissions::from_bits(data.everyone_mask),
            next_owner: Permissions::from_bits(data.next_owner_mask),
        },
    })
}

/// Builds an [`InventoryItem`] from a `FetchInventoryReply` entry (the answer to
/// the legacy per-item `FetchInventory`).
pub(crate) fn inventory_item_from_fetch_reply(
    data: &FetchInventoryReplyInventoryDataBlock,
) -> Result<InventoryItem, sl_wire::WireError> {
    Ok(InventoryItem {
        item_id: InventoryKey::from(data.item_id),
        folder_id: InventoryFolderKey::from(data.folder_id),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.description),
        asset_id: data.asset_id,
        item_type: data.r#type,
        inv_type: data.inv_type,
        flags: data.flags,
        sale_type: data.sale_type,
        sale_price: crate::types::linden_price_from_wire(
            data.sale_type != 0,
            "SalePrice",
            data.sale_price,
        )?,
        creation_date: data.creation_date,
        owner: crate::types::inventory_owner_from_wire(
            data.owner_id,
            data.group_id,
            data.group_owned,
        ),
        // The UDP reply carries no previous-owner id.
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(data.creator_id),
        group: crate::types::group_from_wire(data.group_id),
        permissions: Permissions5 {
            base: Permissions::from_bits(data.base_mask),
            owner: Permissions::from_bits(data.owner_mask),
            group: Permissions::from_bits(data.group_mask),
            everyone: Permissions::from_bits(data.everyone_mask),
            next_owner: Permissions::from_bits(data.next_owner_mask),
        },
    })
}

/// Builds an [`InventoryFolder`] from a `BulkUpdateInventory` folder entry.
pub(crate) fn bulk_update_folder(data: &BulkUpdateInventoryFolderDataBlock) -> InventoryFolder {
    InventoryFolder {
        folder_id: InventoryFolderKey::from(data.folder_id),
        parent_id: crate::types::optional_key_from_wire(data.parent_id),
        name: trimmed_string(&data.name),
        folder_type: data.r#type,
        version: 0,
    }
}

/// Builds an [`InventoryItem`] from a `BulkUpdateInventory` item entry.
pub(crate) fn bulk_update_item(
    data: &BulkUpdateInventoryItemDataBlock,
) -> Result<InventoryItem, sl_wire::WireError> {
    Ok(InventoryItem {
        item_id: InventoryKey::from(data.item_id),
        folder_id: InventoryFolderKey::from(data.folder_id),
        name: trimmed_string(&data.name),
        description: trimmed_string(&data.description),
        asset_id: data.asset_id,
        item_type: data.r#type,
        inv_type: data.inv_type,
        flags: data.flags,
        sale_type: data.sale_type,
        sale_price: crate::types::linden_price_from_wire(
            data.sale_type != 0,
            "SalePrice",
            data.sale_price,
        )?,
        creation_date: data.creation_date,
        owner: crate::types::inventory_owner_from_wire(
            data.owner_id,
            data.group_id,
            data.group_owned,
        ),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(data.creator_id),
        group: crate::types::group_from_wire(data.group_id),
        permissions: Permissions5 {
            base: Permissions::from_bits(data.base_mask),
            owner: Permissions::from_bits(data.owner_mask),
            group: Permissions::from_bits(data.group_mask),
            everyone: Permissions::from_bits(data.everyone_mask),
            next_owner: Permissions::from_bits(data.next_owner_mask),
        },
    })
}

/// Builds a [`NeighborInfo`] from an `EnableSimulator` simulator-info block.
pub(crate) fn neighbor_info(info: &EnableSimulatorSimulatorInfoBlock) -> NeighborInfo {
    // IPPORT is big-endian (network order) on the wire, but the generated field
    // decoder reads it as a little-endian U16, so swap the bytes back to host
    // order here. (IPADDR is raw octets in order and needs no swap.)
    let port = info.port.swap_bytes();
    let sim = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(info.ip)), port);
    let region_handle = RegionHandle(info.handle);
    NeighborInfo {
        region_handle,
        sim,
        grid_coordinates: grid_coordinates_from_handle(region_handle),
    }
}

/// Builds a [`MapRegionInfo`] from a `MapBlockReply` data block (with its
/// optional size block), or `Ok(None)` for a sentinel/empty entry.
///
/// # Errors
///
/// Returns a [`WireError`](sl_wire::WireError) when the entry carries a
/// non-empty but invalid region name (so the datagram is rejected as a hard
/// error rather than silently dropping the entry).
pub(crate) fn map_region_info(
    data: &MapBlockReplyDataBlock,
    size: Option<&MapBlockReplySizeBlock>,
) -> Result<Option<MapRegionInfo>, sl_wire::WireError> {
    // The map sends a sentinel block (0,0 / empty name) for "not found".
    if data.x == 0 && data.y == 0 {
        return Ok(None);
    }
    // An empty name is also a sentinel (→ `Ok(None)`, skipped); a non-empty but
    // invalid name rejects the datagram (a hard error, not a silent drop).
    let Some(name) = sl_wire::region_name_from_wire("Name", &trimmed_string(&data.name))? else {
        return Ok(None);
    };
    // The wire carries the grid index pair as `u16`; widen into the `u32`
    // `GridCoordinates` holds.
    let grid_coordinates = GridCoordinates::new(u32::from(data.x), u32::from(data.y));
    Ok(Some(MapRegionInfo {
        name: Some(name),
        grid_coordinates,
        region_handle: RegionHandle::from(grid_coordinates),
        maturity: Maturity::from_sim_access(data.access),
        region_flags: data.region_flags,
        size_x: size
            .map(|block| u32::from(block.size_x))
            .filter(|&value| value != 0)
            .unwrap_or(256),
        size_y: size
            .map(|block| u32::from(block.size_y))
            .filter(|&value| value != 0)
            .unwrap_or(256),
        agents: data.agents,
        water_height: data.water_height,
        map_image_id: TextureKey::from(data.map_image_id),
    }))
}

/// A whole `MapBlockReply` as a [`MapBlockBatch`]: its echoed flags and every
/// entry, the ones [`map_region_info`] passes over included.
pub(crate) fn map_block_batch(reply: &MapBlockReply) -> MapBlockBatch {
    MapBlockBatch {
        flags: MapRequestFlags(reply.agent_data.flags),
        blocks: reply
            .data
            .iter()
            .enumerate()
            .map(|(index, data)| MapBlockRecord {
                grid_coordinates: GridCoordinates::new(u32::from(data.x), u32::from(data.y)),
                name: trimmed_string(&data.name),
                access: data.access,
                region_flags: data.region_flags,
                water_height: data.water_height,
                agents: data.agents,
                map_image_id: data.map_image_id,
                size: reply.size.get(index).map(|size| (size.size_x, size.size_y)),
            })
            .collect(),
    }
}

/// Builds a [`MapItem`] from a `MapItemReply` data block. Coordinates are global
/// metres; `extra`/`extra2` are type-specific (see [`MapItem`]).
pub(crate) fn map_item(data: &sl_wire::messages::MapItemReplyDataBlock) -> MapItem {
    MapItem {
        position: GlobalCoordinates::new(f64::from(data.x), f64::from(data.y), 0.0),
        id: crate::types::optional_uuid_from_wire(data.id),
        extra: data.extra,
        extra2: data.extra2,
        name: trimmed_string(&data.name),
    }
}

/// Narrows a `MapItem`'s global-metre `f64` coordinate back to the `u32` the
/// `MapItemReply` carries. A map-item coordinate is an integer metre value that
/// originated as the wire `u32`, so the round trip is exact.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a map-item global coordinate is an integer u32 metre value widened to f64"
)]
const fn map_global_to_u32(meters: f64) -> u32 {
    meters as u32
}

/// Encodes a [`MapRegionInfo`] into a `MapBlockReply` `Data` block — the
/// simulator-side inverse of [`map_region_info`]. The grid coordinates are the
/// `u16` the wire carries, and the name is NUL-terminated as a map server sends
/// it. The region size is *not* carried here; it travels in the parallel `Size`
/// block (see [`build_map_block_reply`]).
pub(crate) fn map_region_info_to_data_block(info: &MapRegionInfo) -> MapBlockReplyDataBlock {
    MapBlockReplyDataBlock {
        // the wire field is `u16`; a real region index always fits (saturate
        // defensively rather than panic on a malformed value)
        x: u16::try_from(info.grid_coordinates.x()).unwrap_or(u16::MAX),
        y: u16::try_from(info.grid_coordinates.y()).unwrap_or(u16::MAX),
        name: with_nul(&sl_wire::region_name_to_wire(info.name.as_ref())),
        access: info.maturity.to_sim_access(),
        region_flags: info.region_flags,
        water_height: info.water_height,
        agents: info.agents,
        map_image_id: info.map_image_id.uuid(),
    }
}

/// Builds a `MapBlockReply` reporting `regions`, the simulator-side inverse of
/// the client's `MapBlockRequest`/`MapNameRequest` (decoded into
/// [`Event::MapBlock`] entries). `agent_id` and `flags` fill the agent block (the
/// client ignores them); `flags` is the request's map-layer flag echoed back.
///
/// Variable-sized regions are reported by a parallel `Size` block: it is emitted
/// for every entry — mirroring OpenSim's `SendMapBlock` — whenever any region is
/// not the standard 256 m, and omitted entirely when every region is 256 m (the
/// size the client assumes for a missing block). The `data` array is capped at
/// the 255 entries the wire count byte allows; longer runs must be split across
/// several replies by the caller, as
/// [`SimSession::send_map_block_reply`](crate::SimSession::send_map_block_reply)
/// splits them.
#[must_use]
pub fn build_map_block_reply(
    agent_id: AgentKey,
    flags: MapRequestFlags,
    regions: &[MapRegionInfo],
) -> MapBlockReply {
    let needs_size = regions
        .iter()
        .any(|region| region.size_x != 256 || region.size_y != 256);
    let size = if needs_size {
        regions
            .iter()
            .map(|region| MapBlockReplySizeBlock {
                size_x: u16::try_from(region.size_x).unwrap_or(u16::MAX),
                size_y: u16::try_from(region.size_y).unwrap_or(u16::MAX),
            })
            .collect()
    } else {
        Vec::new()
    };
    MapBlockReply {
        agent_data: MapBlockReplyAgentDataBlock {
            agent_id: agent_id.uuid(),
            flags: flags.0,
        },
        data: regions.iter().map(map_region_info_to_data_block).collect(),
        size,
    }
}

/// Builds a `MapBlockReply` from `batch` entry for entry — the inverse of the
/// client's decoding into [`Event::MapBlockBatch`], and the way a simulator
/// sends what
/// [`build_map_block_reply`] cannot say: an empty cell, the entry that ends a
/// name search.
///
/// The parallel `Size` block is sent when any entry states a size, with the
/// standard 256 m for the entries that do not. The `data` array is capped at
/// the 255 entries the wire count byte allows.
#[must_use]
pub fn build_map_block_batch_reply(agent_id: AgentKey, batch: &MapBlockBatch) -> MapBlockReply {
    let size = if batch.blocks.iter().any(|block| block.size.is_some()) {
        batch
            .blocks
            .iter()
            .map(|block| {
                let (size_x, size_y) = block.size.unwrap_or((256, 256));
                MapBlockReplySizeBlock { size_x, size_y }
            })
            .collect()
    } else {
        Vec::new()
    };
    MapBlockReply {
        agent_data: MapBlockReplyAgentDataBlock {
            agent_id: agent_id.uuid(),
            flags: batch.flags.0,
        },
        data: batch
            .blocks
            .iter()
            .map(|block| MapBlockReplyDataBlock {
                x: u16::try_from(block.grid_coordinates.x()).unwrap_or(u16::MAX),
                y: u16::try_from(block.grid_coordinates.y()).unwrap_or(u16::MAX),
                name: with_nul(&block.name),
                access: block.access,
                region_flags: block.region_flags,
                water_height: block.water_height,
                agents: block.agents,
                map_image_id: block.map_image_id,
            })
            .collect(),
        size,
    }
}

/// Encodes a [`MapItem`] into a `MapItemReply` `Data` block — the simulator-side
/// inverse of [`map_item`]. Coordinates stay global metres; the name is
/// NUL-terminated as a map server sends it.
pub(crate) fn map_item_to_data_block(item: &MapItem) -> MapItemReplyDataBlock {
    MapItemReplyDataBlock {
        x: map_global_to_u32(item.position.x()),
        y: map_global_to_u32(item.position.y()),
        id: crate::types::optional_uuid_to_wire(item.id),
        extra: item.extra,
        extra2: item.extra2,
        name: with_nul(&item.name),
    }
}

/// Builds a `MapItemReply` of the given [`MapItemType`] reporting `items`, the
/// simulator-side inverse of the client's `MapItemRequest` (decoded into an
/// [`Event::MapItems`]). `agent_id` and `flags` fill the agent block (the client
/// ignores them). The `data` array is capped at the 255 entries the wire count
/// byte allows; longer runs must be split across several replies by the caller,
/// as [`SimSession::send_map_item_reply`](crate::SimSession::send_map_item_reply)
/// splits them.
#[must_use]
pub fn build_map_item_reply(
    agent_id: AgentKey,
    flags: MapRequestFlags,
    item_type: MapItemType,
    items: &[MapItem],
) -> MapItemReply {
    MapItemReply {
        agent_data: MapItemReplyAgentDataBlock {
            agent_id: agent_id.uuid(),
            flags: flags.0,
        },
        request_data: MapItemReplyRequestDataBlock {
            item_type: item_type.to_u32(),
        },
        data: items.iter().map(map_item_to_data_block).collect(),
    }
}

/// Builds a [`MapLayer`] from a `MapLayerReply` `LayerData` block. The bounds
/// are inclusive grid coordinates.
pub(crate) fn map_layer(data: &MapLayerReplyLayerDataBlock) -> MapLayer {
    MapLayer {
        // the wire bounds are inclusive corners: (left, bottom) is the
        // lower-left and (right, top) the upper-right; `GridRectangle::new`
        // normalises them
        rect: GridRectangle::new(
            GridCoordinates::new(data.left, data.bottom),
            GridCoordinates::new(data.right, data.top),
        ),
        image_id: TextureKey::from(data.image_id),
    }
}

/// Encodes a [`MapLayer`] into a `MapLayerReply` `LayerData` block — the
/// simulator-side inverse of [`map_layer`].
pub(crate) fn map_layer_to_data_block(layer: &MapLayer) -> MapLayerReplyLayerDataBlock {
    let lower_left = layer.rect.lower_left_corner();
    let upper_right = layer.rect.upper_right_corner();
    MapLayerReplyLayerDataBlock {
        left: lower_left.x(),
        right: upper_right.x(),
        top: upper_right.y(),
        bottom: lower_left.y(),
        image_id: layer.image_id.uuid(),
    }
}

/// Builds a `MapLayerReply` reporting `layers`, the simulator-side inverse of
/// the client's `MapLayerRequest` (decoded into [`Event::MapLayers`]). `agent_id`
/// and `flags` fill the agent block (the client ignores them). The `layer_data`
/// array is capped at the 255 entries the wire count byte allows.
#[must_use]
pub fn build_map_layer_reply(
    agent_id: AgentKey,
    flags: MapRequestFlags,
    layers: &[MapLayer],
) -> MapLayerReply {
    MapLayerReply {
        agent_data: MapLayerReplyAgentDataBlock {
            agent_id: agent_id.uuid(),
            flags: flags.0,
        },
        layer_data: layers.iter().map(map_layer_to_data_block).collect(),
    }
}

/// Builds [`EstateInfo`] from an `estateupdateinfo` `EstateOwnerMessage`'s param
/// list (10 string parameters: name, owner, id, flags, sun, parent, covenant id,
/// covenant timestamp, "1", abuse email).
pub(crate) fn estate_info_from_params(
    params: &[EstateOwnerMessageParamListBlock],
) -> Result<Option<EstateInfo>, sl_wire::WireError> {
    if params.len() < 8 {
        return Ok(None);
    }
    let text = |index: usize| {
        params
            .get(index)
            .map(|block| trimmed_string(&block.parameter))
            .unwrap_or_default()
    };
    // A present-but-malformed parameter is a hard error (rejecting the whole
    // `EstateInfo`) rather than a silently-coerced nil/`0`. The covenant id is
    // an optional notecard (`None` for "no covenant"); every other field is
    // required, so an unparsable value is `InvalidScalar`/`InvalidUuid`.
    Ok(Some(EstateInfo {
        estate_name: text(0),
        estate_owner: parse_uuid_field("estate_owner", &text(1))?,
        estate_id: parse_u32_field("estate_id", &text(2))?,
        estate_flags: RegionFlags::from_legacy(parse_u32_field("estate_flags", &text(3))?),
        sun_position: parse_u32_field("sun_position", &text(4))?,
        parent_estate: parse_u32_field("parent_estate", &text(5))?,
        covenant_id: parse_optional_uuid_field("covenant_id", &text(6))?,
        covenant_timestamp: parse_u32_field("covenant_timestamp", &text(7))?,
        abuse_email: text(9),
    }))
}

/// Builds an [`Event::EstateAccessList`] from a `setaccess` `EstateOwnerMessage`.
/// `param[0]` is the estate id, `param[1]` the single-category code bit,
/// `param[2..=5]` per-category counts, and `param[6..]` the member ids — each a
/// raw 16-byte UUID (not a string).
pub(crate) fn estate_access_from_params(
    params: &[EstateOwnerMessageParamListBlock],
) -> Option<Event> {
    if params.len() < 6 {
        return None;
    }
    let text = |index: usize| {
        params
            .get(index)
            .map(|block| trimmed_string(&block.parameter))
            .unwrap_or_default()
    };
    let estate_id = text(0).parse().unwrap_or(0);
    let code: u32 = text(1).parse().unwrap_or(0);
    let kind = if code & 1 != 0 {
        EstateAccessKind::AllowedAgents
    } else if code & 2 != 0 {
        EstateAccessKind::AllowedGroups
    } else if code & 4 != 0 {
        EstateAccessKind::BannedAgents
    } else if code & 8 != 0 {
        EstateAccessKind::Managers
    } else {
        return None;
    };
    let members = params
        .iter()
        .skip(6)
        .filter_map(|block| {
            let bytes = block.parameter.get(..16)?;
            Uuid::from_slice(bytes).ok()
        })
        .collect();
    Some(Event::EstateAccessList {
        estate_id,
        kind,
        members,
    })
}

/// A decoded CAPS `TeleportFinish` event: the destination simulator address and
/// seed capability plus the destination region's maturity (`SimAccess`) and the
/// teleport flags (how/why the teleport happened).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CapsTeleportFinish {
    /// The destination simulator's UDP address.
    pub(crate) dest: SocketAddr,
    /// The destination region's seed capability URL.
    pub(crate) seed: url::Url,
    /// The destination region's maturity byte (`SimAccess`).
    pub(crate) sim_access: u8,
    /// The `TeleportFlags` bitfield.
    pub(crate) teleport_flags: u32,
    /// The destination region's handle (`RegionHandle`), when the event
    /// carries one. The reference servers always send it; a lure or landmark
    /// teleport has no other way to learn where it landed before the
    /// destination's `AgentMovementComplete`.
    pub(crate) region_handle: Option<RegionHandle>,
}

/// Extracts the destination UDP address, seed capability, maturity, teleport
/// flags and (when present) region handle from a CAPS `TeleportFinish` event
/// body: `{ "Info": [ { "AgentID": <uuid>, "LocationID": <integer>, "SimIP":
/// <binary 4 bytes>, "SimPort": <integer>, "RegionHandle": <u64 binary>,
/// "SeedCapability": <string>, "SimAccess": <integer>, "TeleportFlags":
/// <integer>, "RegionSizeX": <integer>, "RegionSizeY": <integer> } ] }`. The
/// CAPS `SimPort` is a plain host-order integer port (unlike the byte-swapped
/// generated-UDP field). A zero or absent `RegionHandle` decodes as `None`.
pub(crate) fn teleport_finish_from_llsd(body: &Llsd) -> Option<CapsTeleportFinish> {
    let info = body.get("Info").and_then(|info| info.index(0))?;
    let octets: [u8; 4] = info
        .get("SimIP")
        .and_then(Llsd::as_binary)?
        .try_into()
        .ok()?;
    let port = info.get("SimPort").and_then(llsd_port)?;
    // The seed capability is required for the teleport; an empty or unparsable
    // value drops the whole `TeleportFinish` (surfaced as a CAPS-decode failure).
    let seed = sl_wire::url_from_wire(
        "SeedCapability",
        info.get("SeedCapability")
            .and_then(Llsd::as_str)
            .unwrap_or(""),
    )
    .ok()?;
    // `SimAccess` is encoded as an LLSD integer; clamp into the maturity byte.
    let sim_access = info
        .get("SimAccess")
        .and_then(Llsd::as_i32)
        .and_then(|access| u8::try_from(access).ok())
        .unwrap_or(0);
    // `TeleportFlags` is a U32 bitfield carried as an LLSD integer (and some
    // grids encode the high U32 fields as binary), so read it tolerantly.
    let teleport_flags = info.get("TeleportFlags").map_or(0, llsd_u32);
    let region_handle = info
        .get("RegionHandle")
        .map(llsd_u64)
        .filter(|handle| *handle != 0)
        .map(RegionHandle);
    Some(CapsTeleportFinish {
        dest: SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port),
        seed,
        sim_access,
        teleport_flags,
        region_handle,
    })
}

/// Decodes a CAPS `TeleportFailed` event body — how Second Life reports a
/// teleport it refused or gave up on (OpenSim sends the UDP message instead):
/// `{ "Info": [ { "AgentID": <uuid>, "Reason": <string> } ], "AlertInfo":
/// [ { "Message": <string>, "ExtraParams": <string> } ] }`. Returns the reason
/// and the structured alert when the body carries one; `None` when the body
/// has no `Info` block with a `Reason`.
pub(crate) fn teleport_failed_from_caps_llsd(body: &Llsd) -> Option<(String, Option<AlertInfo>)> {
    let reason = body
        .get("Info")
        .and_then(|info| info.index(0))
        .and_then(|info| info.get("Reason"))
        .and_then(Llsd::as_str)?
        .to_owned();
    let alert_info = body
        .get("AlertInfo")
        .and_then(|alert| alert.index(0))
        .map(|alert| AlertInfo {
            message: alert
                .get("Message")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
            extra_params: alert
                .get("ExtraParams")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
        });
    Some((reason, alert_info))
}

/// Serializes a CAPS `TeleportFailed` event body (the inverse of
/// `teleport_failed_from_caps_llsd`), as Second Life sends it: the `Info`
/// block names the agent and the reason, and the `AlertInfo` block is present
/// only when an alert is given.
#[must_use]
pub fn teleport_failed_to_caps_llsd(
    agent_id: AgentKey,
    reason: &str,
    alert_info: Option<&AlertInfo>,
) -> Llsd {
    let info = llsd_map(vec![
        ("AgentID", Llsd::Uuid(agent_id.uuid())),
        ("Reason", Llsd::String(reason.to_owned())),
    ]);
    let mut body = vec![("Info", Llsd::Array(vec![info]))];
    if let Some(alert) = alert_info {
        body.push((
            "AlertInfo",
            Llsd::Array(vec![llsd_map(vec![
                ("Message", Llsd::String(alert.message.clone())),
                ("ExtraParams", Llsd::String(alert.extra_params.clone())),
            ])]),
        ));
    }
    llsd_map(body)
}

/// Extracts a neighbour's region handle and simulator address from a CAPS
/// `EnableSimulator` event body: `{ "SimulatorInfo": [{ "Handle": <u64 binary>,
/// "IP": <4 bytes>, "Port": <integer> }] }`. Unlike the UDP message the port is
/// a plain integer (no byte swap).
pub(crate) fn enable_simulator_from_caps_llsd(body: &Llsd) -> Option<(u64, SocketAddr)> {
    let info = body.get("SimulatorInfo").and_then(|s| s.index(0))?;
    let handle = info.get("Handle").map(llsd_u64)?;
    let octets: [u8; 4] = info.get("IP").and_then(Llsd::as_binary)?.try_into().ok()?;
    let port = info.get("Port").and_then(llsd_port)?;
    Some((
        handle,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port),
    ))
}

/// Extracts the destination region handle, simulator address and seed capability
/// from a CAPS `CrossedRegion` event body: the `RegionData` array carries
/// `RegionHandle` (u64), `SimIP` (4 bytes), `SimPort` (plain integer, no swap)
/// and `SeedCapability` (url).
pub(crate) fn crossed_region_from_caps_llsd(body: &Llsd) -> Option<(u64, SocketAddr, url::Url)> {
    let region = body.get("RegionData").and_then(|r| r.index(0))?;
    let handle = region.get("RegionHandle").map(llsd_u64)?;
    let octets: [u8; 4] = region
        .get("SimIP")
        .and_then(Llsd::as_binary)?
        .try_into()
        .ok()?;
    let port = region.get("SimPort").and_then(llsd_port)?;
    // The seed capability is required for the handover; an empty or unparsable
    // value drops the whole `CrossedRegion` (surfaced as a CAPS-decode failure).
    let seed = sl_wire::url_from_wire(
        "SeedCapability",
        region
            .get("SeedCapability")
            .and_then(Llsd::as_str)
            .unwrap_or(""),
    )
    .ok()?;
    Some((
        handle,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port),
        seed,
    ))
}

/// Extracts the child region's simulator address and seed capability from a CAPS
/// `EstablishAgentCommunication` event body: `{ "sim-ip-and-port": "ip:port",
/// "seed-capability": url }`.
pub(crate) fn establish_agent_communication_from_llsd(
    body: &Llsd,
) -> Option<(SocketAddr, url::Url)> {
    let sim = body.get("sim-ip-and-port").and_then(Llsd::as_str)?;
    let sim: SocketAddr = sim.parse().ok()?;
    // The seed capability is required; an empty or unparsable URL drops the
    // whole establish event (the `.ok()?` matches the `sim` parse above).
    let seed = sl_wire::url_from_wire(
        "seed-capability",
        body.get("seed-capability")
            .and_then(Llsd::as_str)
            .unwrap_or(""),
    )
    .ok()?;
    Some((sim, seed))
}

/// Decodes a CAPS `ScriptRunningReply` event body into the task, script item and
/// run flag. When a region has an event queue (OpenSim's default, and modern SL)
/// a `GetScriptRunning` is answered over it rather than the UDP
/// `ScriptRunningReply`: the body is `{ "Script": [ { "ObjectID": uuid,
/// "ItemID": uuid, "Running": bool, "Mono": bool } ] }`. The ids and run flag are
/// required (a missing or malformed one drops the event).
pub(crate) fn script_running_from_caps_llsd(
    body: &Llsd,
) -> Option<(ObjectKey, InventoryKey, bool)> {
    let script = body.get("Script").and_then(|s| s.index(0))?;
    let object_id = script.get("ObjectID").and_then(Llsd::as_uuid)?;
    let item_id = script.get("ItemID").and_then(Llsd::as_uuid)?;
    let running = script.get("Running").and_then(Llsd::as_bool)?;
    Some((
        ObjectKey::from(object_id),
        InventoryKey::from(item_id),
        running,
    ))
}

/// Decodes a CAPS `AgentStateUpdate` event body into the pathfinding
/// `can_modify_navmesh` flag. The body is `{ "can_modify_navmesh": bool }`;
/// the flag is required (a missing or non-boolean value drops the event).
pub(crate) fn agent_state_update_from_llsd(body: &Llsd) -> Option<bool> {
    body.get("can_modify_navmesh").and_then(Llsd::as_bool)
}

/// Decodes the preferences a CAPS `AgentStateUpdate` body names. With every
/// arrival Second Life pushes a map under `preferences` with the fields of an
/// `AgentPreferences` reply but not the stored values
/// ([`Event::AgentStateUpdate`](crate::Event::AgentStateUpdate)). `None` when
/// the body carries no preferences.
///
/// # Errors
/// The [`sl_wire::WireError`] of a `preferences` member that is not a
/// preferences map.
pub(crate) fn agent_state_preferences_from_llsd(
    body: &Llsd,
) -> Option<Result<sl_wire::AgentPreferences, sl_wire::WireError>> {
    match body.get("preferences") {
        None | Some(Llsd::Undef) => None,
        Some(preferences) => Some(sl_wire::parse_agent_preferences(preferences)),
    }
}

/// Decodes a CAPS `NavMeshStatusUpdate` event body into a [`NavMeshStatus`].
/// The body is `{ region_id: uuid, version: int, status: string }`; the
/// `region_id` is required (the version and status default as the reference
/// viewer does — version `0`, status [`NavMeshBuildStatus::Complete`]).
pub(crate) fn nav_mesh_status_from_llsd(body: &Llsd) -> Option<NavMeshStatus> {
    let region_id = body.get("region_id").and_then(Llsd::as_uuid)?;
    Some(NavMeshStatus {
        region_id,
        version: u32_member(body, "version"),
        status: NavMeshBuildStatus::from_wire(&string_member(body, "status")),
    })
}

/// Decodes a CAPS `AgentDropGroup` event body into the dropped group's key.
/// The body is `{ AgentData: [ { AgentID, GroupID } ] }` (the viewer's
/// `LLAgentDropGroupViewerNode`); the echoed `AgentID` is this agent itself and
/// is dropped, leaving the `GroupID` the simulator removed the agent from. A
/// missing/empty `AgentData` or `GroupID` drops the event.
pub(crate) fn agent_drop_group_from_llsd(body: &Llsd) -> Option<GroupKey> {
    // The sim sometimes double-wraps the payload in a nested `body`.
    let body = body.get("body").unwrap_or(body);
    let first = body.get("AgentData").and_then(Llsd::as_array)?.first()?;
    let group_id = first.get("GroupID").and_then(Llsd::as_uuid)?;
    Some(GroupKey::from(group_id))
}

/// Decodes a CAPS `DisplayNameUpdate` event body into a [`DisplayNameUpdate`].
/// The body is `{ agent_id: uuid, old_display_name: string, agent: <av record>
/// }`; the new-name record (`agent`) is required and carries the same People
/// API fields as a `GetDisplayNames` reply entry — but, unlike that entry, no
/// embedded `id` (it is `LLAvatarName::asLLSD`, which omits it), so the id is
/// taken from the body's top-level `agent_id`. `old_display_name` defaults to
/// empty when absent.
pub(crate) fn display_name_update_from_llsd(body: &Llsd) -> Option<DisplayNameUpdate> {
    let agent_id = body.get("agent_id").and_then(Llsd::as_uuid)?;
    let record = body.get("agent")?;
    let name = DisplayName {
        // The record may carry its own `id`; fall back to the body's `agent_id`.
        id: AgentKey::from(record.get("id").and_then(Llsd::as_uuid).unwrap_or(agent_id)),
        username: string_member(record, "username"),
        display_name: string_member(record, "display_name"),
        legacy_first_name: string_member(record, "legacy_first_name"),
        legacy_last_name: string_member(record, "legacy_last_name"),
        is_display_name_default: record
            .get("is_display_name_default")
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        display_name_expires: string_member(record, "display_name_expires"),
        display_name_next_update: string_member(record, "display_name_next_update"),
        missing: false,
    };
    Some(DisplayNameUpdate {
        old_display_name: string_member(body, "old_display_name"),
        name,
    })
}

/// Decodes a CAPS `SetDisplayNameReply` event body into a [`SetDisplayNameReply`].
/// The body is `{ status: int, reason: string, content: { display_name } | {
/// error_tag, error_description } }`: on success `content.display_name` holds the
/// new name, on failure `content.error_tag` identifies the error (mirroring the
/// viewer's `LLSetDisplayNameReply`). The fields all degrade gracefully, so this
/// is infallible.
pub(crate) fn set_display_name_reply_from_llsd(body: &Llsd) -> SetDisplayNameReply {
    let content = body.get("content");
    let content_string = |key: &str| -> Option<String> {
        content
            .and_then(|map| map.get(key))
            .and_then(Llsd::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    SetDisplayNameReply {
        status: i32_member(body, "status"),
        reason: string_member(body, "reason"),
        new_display_name: content_string("display_name"),
        error_tag: content_string("error_tag"),
    }
}

/// Decodes a CAPS `WindLightRefresh` event body into the interpolate flag. The
/// body is `{ Interpolate: int(0/1) }` (OpenSim `WindlightRefreshEvent`); the
/// sim asks the client to re-fetch the region's environment, interpolating the
/// transition when the flag is non-zero. A missing flag defaults to `false`
/// (apply immediately).
pub(crate) fn windlight_refresh_from_llsd(body: &Llsd) -> bool {
    let body = body.get("body").unwrap_or(body);
    i32_member(body, "Interpolate") != 0
}

/// Decodes a CAPS `SimConsoleResponse` event body into the console output text.
/// Unusually, the body is a bare LLSD string — the command's raw output — not a
/// map (OpenSim `RegionConsoleModule`, Firestorm
/// `llfloaterregiondebugconsole.cpp`).
pub(crate) fn sim_console_response_from_llsd(body: &Llsd) -> String {
    body.as_str().unwrap_or("").to_owned()
}

/// Decodes a CAPS `RequiredVoiceVersion` event body into a
/// [`RequiredVoiceVersion`]. The body is `{ major_version: int, region_name:
/// string, voice_server_type?: string }` (Firestorm
/// `LLViewerRequiredVoiceVersion`); `voice_server_type` is absent on older
/// grids. The fields all degrade gracefully, so this is infallible.
pub(crate) fn required_voice_version_from_llsd(body: &Llsd) -> RequiredVoiceVersion {
    let body = body.get("body").unwrap_or(body);
    RequiredVoiceVersion {
        major_version: i32_member(body, "major_version"),
        region_name: string_member(body, "region_name"),
        voice_server_type: body
            .get("voice_server_type")
            .and_then(Llsd::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
    }
}

/// Decodes a CAPS `OpenRegionInfo` event body into an [`OpenRegionInfo`]. The
/// body is a map of optional OpenSim per-region settings; only the keys the sim
/// chooses to override are present (field names mirror Firestorm
/// `llpanelopenregionsettings.cpp`). Each key is read independently, so this is
/// infallible — an empty body simply yields all-`None`.
pub(crate) fn open_region_info_from_llsd(body: &Llsd) -> OpenRegionInfo {
    let body = body.get("body").unwrap_or(body);
    let flag = |key: &str| body.get(key).and_then(Llsd::as_i32).map(|value| value != 0);
    let real = |key: &str| body.get(key).and_then(Llsd::as_f32);
    let int = |key: &str| body.get(key).and_then(Llsd::as_i32);
    // A position bound is present only when all three components are; the
    // reference viewer reads `*PosX`/`*PosY`/`*PosZ` together.
    let position = |prefix: &str| -> Option<RegionCoordinates> {
        let x = body.get(&format!("{prefix}X")).and_then(Llsd::as_f32)?;
        let y = body.get(&format!("{prefix}Y")).and_then(Llsd::as_f32)?;
        let z = body.get(&format!("{prefix}Z")).and_then(Llsd::as_f32)?;
        Some(RegionCoordinates::new(x, y, z))
    };
    OpenRegionInfo {
        allow_minimap: flag("AllowMinimap"),
        allow_physical_prims: flag("AllowPhysicalPrims"),
        draw_distance: real("DrawDistance"),
        force_draw_distance: flag("ForceDrawDistance"),
        terrain_detail_scale: real("TerrainDetailScale"),
        max_drag_distance: real("MaxDragDistance"),
        min_hole_size: real("MinHoleSize"),
        max_hollow_size: real("MaxHollowSize"),
        max_inventory_items_transfer: int("MaxInventoryItemsTransfer"),
        max_link_count: int("MaxLinkCount"),
        max_link_count_phys: int("MaxLinkCountPhys"),
        max_position: position("MaxPos"),
        min_position: position("MinPos"),
        max_prim_scale: real("MaxPrimScale"),
        max_phys_prim_scale: real("MaxPhysPrimScale"),
        min_prim_scale: real("MinPrimScale"),
        offset_of_utc: int("OffsetOfUTC"),
        offset_of_utc_dst: flag("OffsetOfUTCDST"),
        render_water: flag("RenderWater"),
        say_distance: real("SayDistance"),
        shout_distance: real("ShoutDistance"),
        whisper_distance: real("WhisperDistance"),
        teen_mode: flag("ToggleTeenMode"),
        show_tags: int("ShowTags"),
        enforce_max_build: flag("EnforceMaxBuild"),
        max_groups: int("MaxGroups"),
        allow_parcel_windlight: flag("AllowParcelWindLight"),
    }
}

/// Builds a [`ParcelInfo`] from a CAPS `ParcelProperties` event body.
pub(crate) fn parcel_info_from_llsd(body: &Llsd) -> Option<ParcelInfo> {
    let data = body
        .get("ParcelData")
        .and_then(|parcel_data| parcel_data.index(0))?;
    // The three trailing single-blocks are each encoded as a one-element array
    // holding a map, mirroring the UDP message's `ParcelData` block (read above).
    let block = |key: &str| body.get(key).and_then(|array| array.index(0));
    let age_verification = block("AgeVerificationBlock");
    let region_allow_access = block("RegionAllowAccessBlock");
    let parcel_environment = block("ParcelEnvironmentBlock");
    let i32_field = |key: &str| data.get(key).and_then(Llsd::as_i32).unwrap_or(0);
    let bool_field = |key: &str| data.get(key).and_then(Llsd::as_bool).unwrap_or(false);
    let str_field = |key: &str| {
        data.get(key)
            .and_then(Llsd::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let uuid_field = |key: &str| {
        data.get(key)
            .and_then(Llsd::as_uuid)
            .unwrap_or_else(Uuid::nil)
    };
    Some(ParcelInfo {
        sequence_id: i32_field("SequenceID"),
        request_result: ParcelRequestResult::from_i32(i32_field("RequestResult")),
        snap_selection: bool_field("SnapSelection"),
        self_count: i32_field("SelfCount"),
        other_count: i32_field("OtherCount"),
        public_count: i32_field("PublicCount"),
        local_id: RegionLocalParcelId(i32_field("LocalID")),
        owner: crate::types::owner_key_from_wire(uuid_field("OwnerID"), bool_field("IsGroupOwned")),
        group: crate::types::group_from_wire(uuid_field("GroupID")),
        // OpenSim encodes the `uint` AuctionID as a 4-byte binary LLSD element,
        // so read it tolerantly (binary / integer / string).
        auction_id: data.get("AuctionID").map_or(0, llsd_u32),
        // OpenSim sends ClaimDate as an LLSD `date`; the SL/UDP form is an integer
        // `time_t`. Accept either.
        claim_date: llsd_unix_time(data.get("ClaimDate")),
        claim_price: crate::types::linden_from_wire("ClaimPrice", i32_field("ClaimPrice")).ok()?,
        rent_price: crate::types::linden_from_wire("RentPrice", i32_field("RentPrice")).ok()?,
        aabb_min: region_coords_from_llsd(data.get("AABBMin")),
        aabb_max: region_coords_from_llsd(data.get("AABBMax")),
        area: crate::types::land_area_from_wire("Area", i32_field("Area")).ok()?,
        bitmap: data
            .get("Bitmap")
            .and_then(Llsd::as_binary)
            .map(<[u8]>::to_vec)
            .unwrap_or_default(),
        status: ParcelStatus::from_i32(i32_field("Status")),
        category: ParcelCategory::from_u8(u8::try_from(i32_field("Category")).unwrap_or(0)),
        max_prims: i32_field("MaxPrims"),
        sim_wide_max_prims: i32_field("SimWideMaxPrims"),
        sim_wide_total_prims: i32_field("SimWideTotalPrims"),
        total_prims: i32_field("TotalPrims"),
        owner_prims: i32_field("OwnerPrims"),
        group_prims: i32_field("GroupPrims"),
        other_prims: i32_field("OtherPrims"),
        selected_prims: i32_field("SelectedPrims"),
        parcel_prim_bonus: data
            .get("ParcelPrimBonus")
            .and_then(Llsd::as_f32)
            .unwrap_or(0.0),
        other_clean_time: i32_field("OtherCleanTime"),
        // OpenSim encodes the `uint` ParcelFlags as a 4-byte binary LLSD element,
        // so read it tolerantly (binary / integer / string).
        raw_parcel_flags: data.get("ParcelFlags").map_or(0, llsd_u32),
        // `None` unless the parcel is for sale. A negative L$ price on a
        // for-sale parcel (which a conforming peer never sends) collapses the
        // whole CAPS decode to `None` — surfaced as a `CapsDecodeFailed`
        // diagnostic — rather than masquerading as `0`.
        sale_price: crate::types::linden_price_from_wire(
            sl_wire::ParcelFlags::from_bits(data.get("ParcelFlags").map_or(0, llsd_u32))
                .contains(sl_wire::ParcelFlags::FOR_SALE),
            "SalePrice",
            i32_field("SalePrice"),
        )
        .ok()?,
        name: str_field("Name"),
        description: str_field("Desc"),
        // A non-empty but unparsable URL drops the whole parcel record (the same
        // non-masking stance the `.ok()?` above applies to the sale price).
        music_url: sl_wire::optional_url_from_wire("MusicURL", &str_field("MusicURL")).ok()?,
        media_url: sl_wire::optional_url_from_wire("MediaURL", &str_field("MediaURL")).ok()?,
        media_id: crate::types::optional_key_from_wire(uuid_field("MediaID")),
        // OpenSim encodes MediaAutoScale as an LLSD boolean; `as_bool` also
        // tolerates the integer form.
        media_auto_scale: bool_field("MediaAutoScale"),
        auth_buyer_id: crate::types::optional_key_from_wire(uuid_field("AuthBuyerID")),
        snapshot_id: crate::types::optional_key_from_wire(uuid_field("SnapshotID")),
        pass_price: crate::types::linden_from_wire("PassPrice", i32_field("PassPrice")).ok()?,
        pass_hours: data.get("PassHours").and_then(Llsd::as_f32).unwrap_or(0.0),
        user_location: region_coords_from_llsd(data.get("UserLocation")),
        user_look_at: direction_from_llsd(data.get("UserLookAt")),
        landing_type: LandingType::from_u8(u8::try_from(i32_field("LandingType")).unwrap_or(0)),
        region_push_override: bool_field("RegionPushOverride"),
        region_deny_anonymous: bool_field("RegionDenyAnonymous"),
        region_deny_identified: bool_field("RegionDenyIdentified"),
        region_deny_transacted: bool_field("RegionDenyTransacted"),
        region_deny_age_unverified: age_verification
            .and_then(|map| map.get("RegionDenyAgeUnverified"))
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        region_allow_access_override: region_allow_access
            .and_then(|map| map.get("RegionAllowAccessOverride"))
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        parcel_environment_version: parcel_environment
            .and_then(|map| map.get("ParcelEnvironmentVersion"))
            .and_then(Llsd::as_i32)
            .unwrap_or(0),
        region_allow_environment_override: parcel_environment
            .and_then(|map| map.get("RegionAllowEnvironmentOverride"))
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        // Sent only over the CAPS LLSD form (the UDP message omits them).
        see_avs: data.get("SeeAVs").and_then(Llsd::as_bool),
        any_av_sounds: data.get("AnyAVSounds").and_then(Llsd::as_bool),
        group_av_sounds: data.get("GroupAVSounds").and_then(Llsd::as_bool),
        media_data: block("MediaData").map(|media| ParcelMediaData {
            description: media
                .get("MediaDesc")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
            media_type: media
                .get("MediaType")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
            width: media.get("MediaWidth").and_then(Llsd::as_i32).unwrap_or(0),
            height: media.get("MediaHeight").and_then(Llsd::as_i32).unwrap_or(0),
            looping: media
                .get("MediaLoop")
                .and_then(Llsd::as_bool)
                .unwrap_or(false),
        }),
        media_sharing: block("MediaLinkSharing").map(|sharing| ParcelMediaSharing {
            current_url: sharing
                .get("MediaCurrentURL")
                .and_then(Llsd::as_str)
                .unwrap_or_default()
                .to_owned(),
            allow_navigate: sharing
                .get("MediaAllowNavigate")
                .and_then(Llsd::as_bool)
                .unwrap_or(false),
            prevent_camera_zoom: sharing
                .get("MediaPreventCameraZoom")
                .and_then(Llsd::as_bool)
                .unwrap_or(false),
            url_timeout: sharing
                .get("MediaURLTimeout")
                .and_then(Llsd::as_f32)
                .unwrap_or(0.0),
        }),
        // A `u32` the reference reads as "obscure MOAP" when non-zero.
        obscure_moap: block("ParcelExtendedFlags")
            .and_then(|flags| flags.get("Flags"))
            .map(|flags| llsd_u32(flags) != 0),
    })
}

/// Reads a Unix `time_t` (seconds) from an LLSD value that is either an integer
/// (a `time_t` directly, as Second Life sends) or an ISO-8601 `date` element
/// (`YYYY-MM-DDThh:mm:ssZ`, as OpenSim's parcel encoder emits `ClaimDate`).
/// Returns `0` when absent or unparsable.
pub(crate) fn llsd_unix_time(value: Option<&Llsd>) -> i32 {
    let Some(value) = value else { return 0 };
    if let Some(seconds) = value.as_i32() {
        return seconds;
    }
    value
        .as_str()
        .and_then(parse_iso8601_to_unix)
        .and_then(|seconds| i32::try_from(seconds).ok())
        .unwrap_or(0)
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDThh:mm:ss[.fff][Z]`, or a bare
/// `YYYY-MM-DD`) into a Unix timestamp in seconds. Fractional seconds and the
/// trailing `Z` are ignored and UTC is assumed (the only form the LLSD wire
/// uses). Returns `None` on a malformed string.
pub(crate) fn parse_iso8601_to_unix(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date_part, time_part) = text.split_once('T').unwrap_or((text, ""));

    let mut date_fields = date_part.split('-');
    let year: i64 = date_fields.next()?.parse().ok()?;
    let month: i64 = date_fields.next()?.parse().ok()?;
    let day: i64 = date_fields.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    // Drop the trailing `Z` and any fractional-seconds suffix.
    let time_part = time_part.trim_end_matches('Z');
    let time_part = time_part.split('.').next().unwrap_or("");
    let mut time_fields = time_part.split(':');
    let parse_unit = |field: Option<&str>| -> Option<i64> {
        match field {
            None | Some("") => Some(0),
            Some(value) => value.parse().ok(),
        }
    };
    let hour = parse_unit(time_fields.next())?;
    let minute = parse_unit(time_fields.next())?;
    let second = parse_unit(time_fields.next())?;

    let days = days_from_civil(year, month, day)?;
    days.checked_mul(86_400)?
        .checked_add(hour.checked_mul(3_600)?)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)
}

/// Days since the Unix epoch (1970-01-01) for a proleptic-Gregorian date, via
/// Howard Hinnant's `days_from_civil` algorithm. Returns `None` only on
/// arithmetic overflow (impossible for any realistic year).
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let shifted = if year >= 0 {
        year
    } else {
        year.checked_sub(399)?
    };
    let era = shifted.checked_div(400)?;
    let year_of_era = year.checked_sub(era.checked_mul(400)?)?;
    let month_index = if month > 2 {
        month.checked_sub(3)?
    } else {
        month.checked_add(9)?
    };
    let day_of_year = month_index
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(day)?
        .checked_sub(1)?;
    let day_of_era = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era.checked_div(4)?)?
        .checked_sub(year_of_era.checked_div(100)?)?
        .checked_add(day_of_year)?;
    era.checked_mul(146_097)?
        .checked_add(day_of_era)?
        .checked_sub(719_468)
}

/// Formats a Unix timestamp as the ISO-8601 UTC form the LLSD wire's `date`
/// carries (`YYYY-MM-DDThh:mm:ssZ`) — the inverse of
/// [`parse_iso8601_to_unix`]. `None` for a timestamp outside the calendar's
/// range.
pub(crate) fn unix_to_iso8601(seconds: i64) -> Option<String> {
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

/// Reads a three-component vector (`[x, y, z]` reals) from an LLSD array.
pub(crate) fn vec3_from_llsd(value: Option<&Llsd>) -> (f32, f32, f32) {
    let component = |index: usize| {
        value
            .and_then(|vector| vector.index(index))
            .and_then(Llsd::as_f32)
            .unwrap_or(0.0)
    };
    (component(0), component(1), component(2))
}

/// Reads region-local coordinates (`[x, y, z]` reals) from an LLSD array.
pub(crate) fn region_coords_from_llsd(value: Option<&Llsd>) -> RegionCoordinates {
    let (x, y, z) = vec3_from_llsd(value);
    RegionCoordinates::new(x, y, z)
}

/// Reads a facing direction (`[x, y, z]` reals) from an LLSD array.
pub(crate) fn direction_from_llsd(value: Option<&Llsd>) -> Direction {
    let (x, y, z) = vec3_from_llsd(value);
    Direction::new(x, y, z)
}

/// Reads a two-component vector (`[x, y]` reals) from an LLSD array as `[f32; 2]`.
pub(crate) fn vec2_from_llsd(value: Option<&Llsd>) -> [f32; 2] {
    let component = |index: usize| {
        value
            .and_then(|vector| vector.index(index))
            .and_then(Llsd::as_f32)
            .unwrap_or(0.0)
    };
    [component(0), component(1)]
}

/// Reads an RGBA [`ColorAlpha`] from an LLSD `[r, g, b, a]` real array.
pub(crate) fn color_alpha_from_llsd(value: Option<&Llsd>) -> ColorAlpha {
    let [red, green, blue, alpha] = vec4_from_llsd(value);
    ColorAlpha::new(red, green, blue, alpha)
}

/// Reads an RGB [`Color`] from an LLSD `[r, g, b]` real array.
pub(crate) fn color_from_llsd(value: Option<&Llsd>) -> Color {
    let (red, green, blue) = vec3_from_llsd(value);
    Color::new(red, green, blue)
}

/// Reads a [`Scale`] from an LLSD `[x, y, z]` real array.
pub(crate) fn scale_from_llsd(value: Option<&Llsd>) -> Scale {
    let (x, y, z) = vec3_from_llsd(value);
    Scale::new(x, y, z)
}

/// Reads a [`Glow`] from an LLSD `[size, reserved, focus]` real array.
pub(crate) fn glow_from_llsd(value: Option<&Llsd>) -> Glow {
    let (size, reserved, focus) = vec3_from_llsd(value);
    Glow::new(size, reserved, focus)
}

/// Reads a [`CloudPosDensity`] from an LLSD `[x, y, density]` real array.
pub(crate) fn cloud_pos_density_from_llsd(value: Option<&Llsd>) -> CloudPosDensity {
    let (position_x, position_y, density) = vec3_from_llsd(value);
    CloudPosDensity::new(position_x, position_y, density)
}

/// Reads a four-component vector (`[x, y, z, w]` reals) from an LLSD array as
/// `[f32; 4]`.
fn vec4_from_llsd(value: Option<&Llsd>) -> [f32; 4] {
    let component = |index: usize| {
        value
            .and_then(|vector| vector.index(index))
            .and_then(Llsd::as_f32)
            .unwrap_or(0.0)
    };
    [component(0), component(1), component(2), component(3)]
}

/// Reads a quaternion (`[x, y, z, w]` reals) from an LLSD array. The trailing
/// component is the quaternion's scalar part ([`Rotation::s`]).
fn rotation_from_llsd(value: Option<&Llsd>) -> Rotation {
    let [x, y, z, s] = vec4_from_llsd(value);
    Rotation { x, y, z, s }
}

/// Reads an `f32` from an LLSD map member, defaulting to `0.0`.
fn f32_member(map: &Llsd, key: &str) -> f32 {
    map.get(key).and_then(Llsd::as_f32).unwrap_or(0.0)
}

/// Reads a UUID from an LLSD map member, defaulting to nil.
pub(crate) fn uuid_member(map: &Llsd, key: &str) -> Uuid {
    map.get(key)
        .and_then(Llsd::as_uuid)
        .unwrap_or_else(Uuid::nil)
}

/// Reads an optional texture id from an LLSD map member: a nil or absent id
/// becomes `None` — the "use the viewer default" sentinel for the EEP
/// sky/water texture slots.
pub(crate) fn optional_texture_member(map: &Llsd, key: &str) -> Option<TextureKey> {
    let raw = uuid_member(map, key);
    (!raw.is_nil()).then(|| TextureKey::from(raw))
}

/// Encodes an optional texture id as an LLSD UUID: `None` emits the nil
/// "use the viewer default" sentinel (the inverse of
/// [`optional_texture_member`]).
pub(crate) fn optional_texture_to_llsd(texture: Option<TextureKey>) -> Llsd {
    Llsd::Uuid(texture.map_or_else(Uuid::nil, |key| key.uuid()))
}

/// Parses a text-form UUID strictly: a value that does not parse is a hard
/// [`WireError::InvalidUuid`] rather than the silently-coerced nil UUID. Used
/// where the wire carries an id as a string (e.g. an `EstateOwnerMessage`
/// parameter or an `EventInfoReply` creator).
pub(crate) fn parse_uuid_field(
    field: &'static str,
    value: &str,
) -> Result<Uuid, sl_wire::WireError> {
    Uuid::parse_str(value.trim()).map_err(|_err| sl_wire::WireError::InvalidUuid {
        field: field.into(),
        value: value.to_owned(),
    })
}

/// Parses an optional text-form UUID: an empty/whitespace value is the "absent"
/// sentinel and yields `None`; a present value parses strictly (a malformed id
/// is a hard [`WireError::InvalidUuid`], never silently the nil UUID).
pub(crate) fn parse_optional_uuid_field(
    field: &'static str,
    value: &str,
) -> Result<Option<Uuid>, sl_wire::WireError> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    parse_uuid_field(field, value).map(Some)
}

/// Parses a text-form integer strictly: a value that does not parse is a hard
/// [`WireError::InvalidScalar`] rather than a silently-coerced `0`.
pub(crate) fn parse_u32_field(field: &'static str, value: &str) -> Result<u32, sl_wire::WireError> {
    value
        .trim()
        .parse()
        .map_err(|_err| sl_wire::WireError::InvalidScalar {
            field: field.into(),
            value: value.to_owned(),
        })
}

/// Reads an `i32` from an LLSD map member, defaulting to `0`.
pub(crate) fn i32_member(map: &Llsd, key: &str) -> i32 {
    map.get(key).and_then(Llsd::as_i32).unwrap_or(0)
}

/// Reads a UUID from an LLSD value tolerantly: a `uuid` element, or a string
/// holding the canonical UUID text (Second Life's offline-IM and conference
/// records encode ids either way). Defaults to nil.
pub(crate) fn llsd_uuid(value: &Llsd) -> Uuid {
    value
        .as_uuid()
        .or_else(|| value.as_str().and_then(|s| Uuid::parse_str(s.trim()).ok()))
        .unwrap_or_else(Uuid::nil)
}

/// Reads a UUID from an LLSD map member tolerantly (see [`llsd_uuid`]).
pub(crate) fn uuid_member_lenient(map: &Llsd, key: &str) -> Uuid {
    map.get(key).map_or_else(Uuid::nil, llsd_uuid)
}

/// Reads a `u32` from an LLSD map member tolerantly (see [`llsd_u32`]).
pub(crate) fn u32_member(map: &Llsd, key: &str) -> u32 {
    map.get(key).map_or(0, llsd_u32)
}

/// Reads a string from an LLSD map member, defaulting to empty.
pub(crate) fn string_member(map: &Llsd, key: &str) -> String {
    map.get(key).and_then(Llsd::as_str).unwrap_or("").to_owned()
}

/// Decodes a `u64` from an LLSD value as the viewer's `ll_U64_from_sd` does:
/// from an 8-byte big-endian binary, a hex/decimal string, or an integer.
/// Reads a `u32` from an LLSD value that may be a 4-byte big-endian binary
/// element (how OpenSim encodes `uint` fields such as `ParcelFlags`), an
/// integer, or a decimal/hex string.
pub(crate) fn llsd_u32(value: &Llsd) -> u32 {
    match value {
        Llsd::Binary(bytes) if bytes.len() >= 4 => bytes
            .iter()
            .take(4)
            .fold(0u32, |acc, &byte| (acc << 8) | u32::from(byte)),
        Llsd::String(s) => {
            let trimmed = s.trim().trim_start_matches("0x");
            u32::from_str_radix(trimmed, 16)
                .ok()
                .or_else(|| s.trim().parse().ok())
                .unwrap_or(0)
        }
        // A **bit pattern**, not a range conversion: a mask with the top bit set
        // is written `<integer>-1</integer>`, and `try_from` would discard it as
        // out of range where the reference reads it straight back out of the
        // two's complement (`sl-wire`'s `upload_mask` documents the same rule).
        Llsd::Integer(i) => i.cast_unsigned(),
        _ => 0,
    }
}

/// Reads an IP port from an LLSD value: an integer, a 2- or 4-byte big-endian
/// binary element, or a decimal string.
///
/// Tolerant for the reason [`llsd_u32`] is — an LLSD writer chooses the
/// encoding, and this workspace has now been bitten twice by assuming the
/// integer form. The stakes are higher here than a wrong number: each caller
/// takes the port with `?`, so a port it cannot read drops the whole
/// `TeleportFinish` / `CrossedRegion` / `EnableSimulator` it was part of, and
/// the teleport simply never happens.
fn llsd_port(value: &Llsd) -> Option<u16> {
    match value {
        Llsd::Integer(i) => u16::try_from(*i).ok(),
        Llsd::Binary(bytes) if bytes.len() == 2 => Some(
            bytes
                .iter()
                .fold(0u16, |acc, &byte| (acc << 8) | u16::from(byte)),
        ),
        Llsd::Binary(bytes) if bytes.len() >= 4 => u16::try_from(llsd_u32(value)).ok(),
        Llsd::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Decodes the `ReadOfflineMsgs` capability reply (#28) into [`InstantMessage`]s.
/// Second Life answers an array whose one element is the array of
/// per-message maps (measured on aditi, 2026-10-13 —
/// `book/src/gridspec/chat.md`), which is also the only array form the
/// reference viewer reads; a bare array of maps and a map with a `messages`
/// array are read too. Each record mirrors an `ImprovedInstantMessage` and is
/// marked [`InstantMessage::offline`].
pub(crate) fn offline_messages_from_llsd(body: &Llsd) -> Vec<InstantMessage> {
    let records = match body.as_array() {
        Some([Llsd::Array(inner)]) => inner.as_slice(),
        Some(records) => records,
        None => body
            .get("messages")
            .and_then(Llsd::as_array)
            .unwrap_or_default(),
    };
    records
        .iter()
        .filter_map(offline_message_from_record)
        .collect()
}

/// Decodes one offline-IM record map into an [`InstantMessage`]; returns `None`
/// for a non-map element.
pub(crate) fn offline_message_from_record(record: &Llsd) -> Option<InstantMessage> {
    if !matches!(record, Llsd::Map(_)) {
        return None;
    }
    let dialog = ImDialog::from_u8(u8::try_from(i32_member(record, "dialog")).unwrap_or(0));
    // Second Life states every record's `transaction-id` as nil and puts the
    // id the same message carries over UDP into `asset_id`: the session id of
    // a typed message or an automatic reply, the object's id for a script's.
    // An offer's or an invitation's id stays nil, as the reference viewer
    // keeps it: that nil is what says the offer must be answered over the
    // offline capabilities.
    let transaction_id = record
        .get("transaction-id")
        .or_else(|| record.get("transaction_id"))
        .map(llsd_uuid)
        .filter(|id| !id.is_nil());
    // The reference viewer hands `asset_id` on as its `aux_id`
    // (`LLIMProcessing::processNewMessage`), which says what the UDP message
    // carries elsewhere: an inventory offer's transaction id, an invitation's
    // or a notice's group. It is folded back in here, so a record reads as the
    // same message over UDP does.
    let aux_id = record
        .get("asset_id")
        .map(llsd_uuid)
        .filter(|id| !id.is_nil());
    let id = match (transaction_id, dialog) {
        (Some(id), _) => id,
        (
            None,
            ImDialog::Message
            | ImDialog::DoNotDisturbAutoResponse
            | ImDialog::FromTask
            | ImDialog::InventoryOffered
            | ImDialog::TaskInventoryOffered,
        ) => aux_id.unwrap_or_else(Uuid::nil),
        (None, _) => Uuid::nil(),
    };
    let mut binary_bucket = record
        .get("binary_bucket")
        .and_then(Llsd::as_binary)
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    let mut from_agent_id = uuid_member_lenient(record, "from_agent_id");
    let mut from_group = record.get("from_group").is_some_and(llsd_flag);
    match (dialog, aux_id) {
        // Second Life names the inviter, not the group, as an invitation's
        // sender, and the group in `asset_id` (measured on aditi, 2026-10-14
        // — `book/src/gridspec/groups.md`); over UDP the group is the sender.
        (ImDialog::GroupInvitation, Some(group)) if !from_group => {
            from_agent_id = group;
            from_group = true;
        }
        // A notice's group is in `asset_id` and its attachment in a text
        // bucket, `type|wearable type|name`; the UDP bucket is rebuilt from
        // them.
        (ImDialog::GroupNotice | ImDialog::GroupNoticeRequested, Some(group)) => {
            binary_bucket = notice_bucket_from_text(group, &binary_bucket);
        }
        _ => {}
    }
    Some(InstantMessage {
        from_agent_id: AgentKey::from(from_agent_id),
        from_agent_name: string_member(record, "from_agent_name"),
        to_agent_id: AgentKey::from(uuid_member_lenient(record, "to_agent_id")),
        dialog,
        from_group,
        region_id: crate::types::optional_uuid_from_wire(uuid_member_lenient(record, "region_id")),
        position: offline_message_position(record),
        offline: true,
        timestamp: crate::types::optional_u32_from_wire(u32_member(record, "timestamp")),
        id,
        parent_estate_id: u32_member(record, "parent_estate_id"),
        message: string_member(record, "message"),
        binary_bucket,
    })
}

/// Reads an offline-IM record's `from_group`: a boolean, an integer, or the
/// string `"Y"` (the reference reads all three).
fn llsd_flag(value: &Llsd) -> bool {
    match value {
        Llsd::Boolean(flag) => *flag,
        Llsd::Integer(number) => *number != 0,
        Llsd::String(text) => text == "Y",
        _ => false,
    }
}

/// Rebuilds the UDP bucket of a group notice — `has inventory`, the asset
/// type, the group and the item's NUL-terminated name — from the text bucket
/// `ReadOfflineMsgs` carries, `type|wearable type|name`, which the reference
/// reads only when it is longer than one byte.
fn notice_bucket_from_text(group: Uuid, text: &[u8]) -> Vec<u8> {
    let mut bucket = Vec::with_capacity(19);
    let attachment = (text.len() > 1)
        .then(|| {
            let text = String::from_utf8_lossy(text);
            let text = text.trim_end_matches('\0');
            let mut parts = text.split('|');
            let asset_type = parts.next()?.trim().parse::<u8>().ok()?;
            let _wearable_type = parts.next();
            Some((asset_type, parts.next().unwrap_or("").to_owned()))
        })
        .flatten();
    let (has_inventory, asset_type, name) = attachment
        .map_or((0, 0, String::new()), |(asset_type, name)| {
            (1, asset_type, name)
        });
    bucket.push(has_inventory);
    bucket.push(asset_type);
    bucket.extend_from_slice(group.as_bytes());
    bucket.extend_from_slice(name.as_bytes());
    bucket.push(0);
    bucket
}

/// Reads an offline-IM record's region-local position, from either a `position`
/// `[x, y, z]` array or the `local_x`/`local_y`/`local_z` members.
pub(crate) fn offline_message_position(record: &Llsd) -> RegionCoordinates {
    if let Some(array) = record.get("position").and_then(Llsd::as_array) {
        return RegionCoordinates::new(
            array.first().and_then(Llsd::as_f32).unwrap_or(0.0),
            array.get(1).and_then(Llsd::as_f32).unwrap_or(0.0),
            array.get(2).and_then(Llsd::as_f32).unwrap_or(0.0),
        );
    }
    RegionCoordinates::new(
        record.get("local_x").and_then(Llsd::as_f32).unwrap_or(0.0),
        record.get("local_y").and_then(Llsd::as_f32).unwrap_or(0.0),
        record.get("local_z").and_then(Llsd::as_f32).unwrap_or(0.0),
    )
}

/// Decodes a `ChatterBoxInvitation` CAPS event body (#28, #45) into an
/// [`Event::ConferenceInvited`], reading the nested
/// `instantmessage.message_params`. Returns `None` if the structure is absent.
///
/// Beyond the session id, inviter and message, this surfaces the session
/// classification and labelling fields the simulator carries but the viewer's
/// `LLViewerChatterBoxInvitation` reads: the `type` dialog byte (group vs.
/// ad-hoc conference vs. P2P), `from_group`, the region/position/estate/
/// timestamp source fields, and the `binary_bucket` (nested under
/// `message_params.data`, as both OpenSim and the reference viewer encode it).
pub(crate) fn chatterbox_invitation_from_llsd(body: &Llsd) -> Option<Event> {
    // A text invite carries its fields under `instantmessage.message_params`; a
    // voice / immediate invite carries `session_id`/`from_id`/`from_name` at the
    // top level of `body` instead (Firestorm `llimview.cpp:5047`/`:5196`/`:5215`).
    // Prefer the text params when present, else fall back to the top-level shape.
    if let Some(params) = body
        .get("instantmessage")
        .and_then(|im| im.get("message_params"))
    {
        // OpenSim/SL nest the bucket under `data`; tolerate a flat `binary_bucket`.
        let binary_bucket = params
            .get("data")
            .and_then(|data| data.get("binary_bucket"))
            .or_else(|| params.get("binary_bucket"))
            .and_then(Llsd::as_binary)
            .map_or_else(Vec::new, <[u8]>::to_vec);
        let session_id = uuid_member_lenient(params, "id");
        let from_agent_id = AgentKey::from(uuid_member_lenient(params, "from_id"));
        return Some(Event::ConferenceInvited {
            session_id,
            from_agent_id,
            from_name: string_member(params, "from_name"),
            dialog: ImDialog::from_u8(u8::try_from(i32_member(params, "type")).unwrap_or(0)),
            session: invited_session_kind(body, params, session_id, from_agent_id),
            session_name: string_member(body, "session_name"),
            message: string_member(params, "message"),
            channel: invite_channel_from_llsd(body),
            region_id: uuid_member_lenient(params, "region_id"),
            position: llsd_position(params),
            parent_estate_id: u32_member(params, "parent_estate_id"),
            timestamp: crate::types::optional_u32_from_wire(u32_member(params, "timestamp")),
            binary_bucket,
        });
    }
    // Voice / immediate path: require at least a top-level session id; the
    // text-only fields (message, region, estate, bucket) are absent here and
    // default. The dialog defaults to the ad-hoc conference start.
    let session_id = body.get("session_id")?.as_uuid().unwrap_or_default();
    let from_agent_id = AgentKey::from(uuid_member_lenient(body, "from_id"));
    Some(Event::ConferenceInvited {
        session_id,
        from_agent_id,
        from_name: string_member(body, "from_name"),
        dialog: ImDialog::SessionConferenceStart,
        session: invited_session_kind(body, body, session_id, from_agent_id),
        session_name: string_member(body, "session_name"),
        message: String::new(),
        channel: invite_channel_from_llsd(body),
        region_id: Uuid::nil(),
        position: RegionCoordinates::new(0.0, 0.0, 0.0),
        parent_estate_id: 0,
        timestamp: None,
        binary_bucket: Vec::new(),
    })
}

/// The `voice.invitation_type` of a `ChatterBoxInvitation` that invites to a
/// 1:1 call: the simulator's multi-agent session types, to which the reference
/// adds `P2P_CHAT_SESSION` because WebRTC carries a 1:1 call over the
/// multi-agent mechanism (`EMultiAgentChatSessionType`, `llimview.cpp`).
const P2P_CHAT_SESSION: i32 = 2;

/// Which session a `ChatterBoxInvitation` invites to, as the invitation states
/// it. A voice invitation whose `voice.invitation_type` is
/// [`P2P_CHAT_SESSION`] is a 1:1 call with the inviter, which the reference
/// opens as a P2P session (`LLViewerChatterBoxInvitation::post`,
/// `inviteToSession` with `IM_SESSION_P2P_INVITE`); otherwise `from_group`
/// (in `params`, the text invitation's `message_params` or the voice
/// invitation's top level) names a group session, and anything else is an
/// ad-hoc conference — which the session may still read as a group's, since
/// Second Life invites to one with `from_group` clear.
fn invited_session_kind(
    body: &Llsd,
    params: &Llsd,
    session_id: Uuid,
    from_agent_id: AgentKey,
) -> ChatSessionKind {
    let p2p = body
        .get("voice")
        .and_then(|voice| voice.get("invitation_type"))
        .and_then(Llsd::as_i32)
        == Some(P2P_CHAT_SESSION);
    if p2p {
        ChatSessionKind::Direct {
            peer: from_agent_id,
        }
    } else if params
        .get("from_group")
        .and_then(Llsd::as_bool)
        .unwrap_or(false)
    {
        ChatSessionKind::Group {
            group_id: GroupKey::from(session_id),
        }
    } else {
        ChatSessionKind::Conference {
            id: ImSessionId::from(session_id),
        }
    }
}

/// Classifies which channel(s) a `ChatterBoxInvitation` body invites us to: a
/// top-level `instantmessage` sub-map is a **text** invite, a `voice` sub-map a
/// **voice** invite, and both present is [`InviteChannel::Both`] (Firestorm
/// `llimview.cpp:5047`/`:5196`). A body with neither defaults to text — OpenSim's
/// group/conference invites carry only `instantmessage`.
pub(crate) fn invite_channel_from_llsd(body: &Llsd) -> InviteChannel {
    let has_text = body.get("instantmessage").is_some();
    let has_voice = body.get("voice").is_some();
    match (has_text, has_voice) {
        (true, true) => InviteChannel::Both,
        (false, true) => InviteChannel::Voice,
        _ => InviteChannel::Text,
    }
}

/// Builds a `ChatSessionRequest` capability POST body: `{ "method": <method>,
/// "session-id": <session_id> }`, the shape Firestorm's `chatterBoxInvitationCoro`
/// sends to accept or decline a chat-session invitation (`llimview.cpp:673`). The
/// `method` is [`CHAT_SESSION_ACCEPT`](crate::CHAT_SESSION_ACCEPT) or
/// [`CHAT_SESSION_DECLINE`](crate::CHAT_SESSION_DECLINE).
#[must_use]
pub fn chat_session_request_body(method: &str, session_id: Uuid) -> String {
    llsd_map(vec![
        ("method", Llsd::String(method.to_owned())),
        ("session-id", Llsd::Uuid(session_id)),
    ])
    .to_llsd_xml()
}

/// Parses a `ChatSessionRequest` capability POST body into its `(method,
/// session-id)` pair — the inverse of [`chat_session_request_body`], for the
/// server side of the cap. Returns `None` when the body carries no `method`
/// member (the request is unroutable without one); a missing or malformed
/// `session-id` parses leniently as the nil uuid.
#[must_use]
pub fn chat_session_request_from_llsd(body: &Llsd) -> Option<(String, Uuid)> {
    let method = body.get("method").and_then(Llsd::as_str)?.to_owned();
    let session_id = uuid_member_lenient(body, "session-id");
    Some((method, session_id))
}

/// Builds a `ChatSessionRequest` capability POST body that names a **list of
/// agents**: `{ "method": <method>, "session-id": <id>, "params": [<uuids>] }`.
///
/// Two methods use this shape:
/// [`CHAT_SESSION_START_CONFERENCE`](crate::CHAT_SESSION_START_CONFERENCE),
/// whose `session-id` is the *temporary* one the client minted (Firestorm's
/// `startConferenceCoro`, `llimview.cpp:576`), and
/// [`CHAT_SESSION_INVITE`](crate::CHAT_SESSION_INVITE), whose `session-id` is
/// an already-open session (`LLFloaterIMSession::inviteToSession`,
/// `llfloaterimsession.cpp:1242`).
///
/// The reference's conference start additionally sends an
/// `alt_params.voice_server_type`; we send no voice preference, so it is
/// omitted (the grid then uses the region's).
#[must_use]
pub fn chat_session_agents_body(method: &str, session_id: Uuid, agents: &[AgentKey]) -> String {
    let params = agents
        .iter()
        .map(|agent| Llsd::Uuid(agent.uuid()))
        .collect();
    llsd_map(vec![
        ("method", Llsd::String(method.to_owned())),
        ("session-id", Llsd::Uuid(session_id)),
        ("params", Llsd::Array(params)),
    ])
    .to_llsd_xml()
}

/// Parses the agent list of a `ChatSessionRequest` body's `params` — the
/// inverse of [`chat_session_agents_body`], for the server side of the cap.
/// Non-uuid entries are skipped; a body with no `params` at all answers an
/// empty list (a conference or an invitation of nobody, which the caller
/// refuses).
#[must_use]
pub fn chat_session_agent_params_from_llsd(body: &Llsd) -> Vec<AgentKey> {
    let Some(Llsd::Array(params)) = body.get("params") else {
        return Vec::new();
    };
    params
        .iter()
        .filter_map(Llsd::as_uuid)
        .map(AgentKey::from)
        .collect()
}

/// Builds a `ChatSessionRequest` [`call`](crate::CHAT_SESSION_CALL) body, the
/// request for a session's voice channel: `{ "method": "call", "session-id":
/// <id>, "alt_params": { "preferred_voice_server_type": <backend> } }`, as
/// `LLVoiceChannelGroup::voiceCallCapCoro` (`llvoicechannel.cpp`) builds it.
#[must_use]
pub fn chat_session_call_body(session_id: Uuid, voice_server_type: &str) -> String {
    llsd_map(vec![
        ("method", Llsd::String(crate::CHAT_SESSION_CALL.to_owned())),
        ("session-id", Llsd::Uuid(session_id)),
        (
            "alt_params",
            llsd_map(vec![(
                "preferred_voice_server_type",
                Llsd::String(voice_server_type.to_owned()),
            )]),
        ),
    ])
    .to_llsd_xml()
}

/// Builds a `ChatSessionRequest`
/// [`start p2p voice`](crate::CHAT_SESSION_START_P2P_VOICE) body, the start of
/// a 1:1 call on a backend without a peer-to-peer relay: `{ "method": "start
/// p2p voice", "session-id": <1:1 session id>, "params": <other agent>,
/// "alt_params": { "voice_server_type": <backend> } }`, as `startP2PVoiceCoro`
/// (`llimview.cpp`) builds it. Unlike a conference start, `params` is a
/// single uuid, not an array, and the alternative parameter is
/// `voice_server_type`, not `preferred_voice_server_type`.
#[must_use]
pub fn chat_session_start_p2p_voice_body(
    session_id: Uuid,
    peer: AgentKey,
    voice_server_type: &str,
) -> String {
    llsd_map(vec![
        (
            "method",
            Llsd::String(crate::CHAT_SESSION_START_P2P_VOICE.to_owned()),
        ),
        ("session-id", Llsd::Uuid(session_id)),
        ("params", Llsd::Uuid(peer.uuid())),
        (
            "alt_params",
            llsd_map(vec![(
                "voice_server_type",
                Llsd::String(voice_server_type.to_owned()),
            )]),
        ),
    ])
    .to_llsd_xml()
}

/// Reads the other agent of a
/// [`start p2p voice`](crate::CHAT_SESSION_START_P2P_VOICE) body's `params` —
/// the inverse of [`chat_session_start_p2p_voice_body`], for the server side
/// of the cap. `None` when `params` is absent or not a uuid.
#[must_use]
pub fn chat_session_p2p_peer_from_llsd(body: &Llsd) -> Option<AgentKey> {
    body.get("params")
        .and_then(Llsd::as_uuid)
        .map(AgentKey::from)
}

/// Reads the backend a `ChatSessionRequest` body names in its `alt_params`:
/// `preferred_voice_server_type` (a [`call`](crate::CHAT_SESSION_CALL)) or
/// `voice_server_type` (a [`start p2p
/// voice`](crate::CHAT_SESSION_START_P2P_VOICE)), whichever is present — for
/// the server side of the cap. `None` when the body names neither.
#[must_use]
pub fn chat_session_voice_server_type_from_llsd(body: &Llsd) -> Option<String> {
    let alt_params = body.get("alt_params")?;
    optional_string_member(alt_params, "preferred_voice_server_type")
        .or_else(|| optional_string_member(alt_params, "voice_server_type"))
}

/// Serializes a [`VoiceChannelInfo`] as the session-voice LLSD map an
/// invitation's `voice` body, an accept's `voice_channel_info` and a `call`
/// reply's `voice_credentials` carry — the inverse of
/// `voice_channel_info_from_llsd`. Only the fields that are set are written.
#[must_use]
pub fn voice_channel_info_to_llsd(info: &VoiceChannelInfo) -> Llsd {
    let mut entries = Vec::new();
    if let Some(uri) = &info.channel_uri {
        entries.push(("channel_uri", Llsd::String(uri.to_wire())));
    }
    if let Some(credentials) = &info.channel_credentials {
        entries.push(("channel_credentials", Llsd::String(credentials.clone())));
    }
    if let Some(server_type) = &info.voice_server_type {
        entries.push(("voice_server_type", Llsd::String(server_type.clone())));
    }
    if let Some(handle) = &info.session_handle {
        entries.push(("session_handle", Llsd::String(handle.clone())));
    }
    llsd_map(entries)
}

/// Serializes the reply to a [`call`](crate::CHAT_SESSION_CALL) request: `{
/// "voice_credentials": <channel> }`, the member
/// `LLVoiceChannelGroup::voiceCallCapCoro` hands to `setChannelInfo`.
#[must_use]
pub fn chat_session_call_reply_to_llsd(channel: &VoiceChannelInfo) -> Llsd {
    llsd_map(vec![(
        "voice_credentials",
        voice_channel_info_to_llsd(channel),
    )])
}

/// Projects a display-name record onto an [`AvatarPickerResult`] — how an
/// `AvatarPickerSearch` match reaches the picker. The legacy pair comes straight
/// across, and the two fields the UDP path cannot fill (username, display name)
/// carry the search's whole point: matching, and showing, the modern identity.
pub(crate) fn avatar_picker_result(name: &DisplayName) -> AvatarPickerResult {
    AvatarPickerResult {
        avatar_id: name.id,
        first_name: name.legacy_first_name.clone(),
        last_name: name.legacy_last_name.clone(),
        username: name.username.clone(),
        display_name: name.display_name.clone(),
    }
}

/// Decodes a `ChatterBoxSessionStartReply` CAPS event body into an
/// [`Event::ChatSessionStarted`] — the grid's answer to a session start,
/// carrying the id the session actually has next to the temporary one we minted
/// (OpenSim `EventQueueGetHandlers.cs:272`, Firestorm
/// `LLViewerChatterBoxSessionStartReply::post`). Returns `None` when the body
/// names no session at all.
///
/// The name / voice flag live under `session_info` on a success reply; a failure
/// reply carries a top-level `error` instead.
pub(crate) fn chatterbox_session_start_reply_from_llsd(body: &Llsd) -> Option<Event> {
    let temp_session_id = body.get("temp_session_id").and_then(Llsd::as_uuid);
    let success = body.get("success").and_then(Llsd::as_bool).unwrap_or(false);
    // A refusal names only the session that was asked for (the reference reads
    // `session_id` on success alone): it stands for both ids then.
    let session_id = match body.get("session_id").and_then(Llsd::as_uuid) {
        Some(session_id) => session_id,
        None if !success => temp_session_id?,
        None => return None,
    };
    let info = body.get("session_info");
    Some(Event::ChatSessionStarted {
        temp_session_id: ImSessionId::from(temp_session_id.unwrap_or(session_id)),
        session_id: ImSessionId::from(session_id),
        success,
        session_name: info.map_or_else(String::new, |info| string_member(info, "session_name")),
        voice_enabled: info
            .and_then(|info| info.get("voice_enabled"))
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        error: string_member(body, "error"),
    })
}

/// Decodes a `ChatterBoxSessionEventReply` CAPS event body — the grid's answer
/// to something said or done in a session (`LLViewerChatterBoxSessionEventReply`,
/// `llimview.cpp:4923`): `{ session_id, success, event, error }`.
pub(crate) fn chatterbox_session_event_reply_from_llsd(body: &Llsd) -> Event {
    Event::ChatSessionEventReply {
        session_id: uuid_member_lenient(body, "session_id"),
        success: body.get("success").and_then(Llsd::as_bool).unwrap_or(false),
        event: string_member(body, "event"),
        error: string_member(body, "error"),
    }
}

/// Serializes an [`Event::ChatSessionEventReply`] as a
/// `ChatterBoxSessionEventReply` event body (inverse of
/// `chatterbox_session_event_reply_from_llsd`): `{ session_id, success,
/// event, error }`, as Second Life refuses a line (`group-chat` census). Any
/// other [`Event`] variant serializes as undefined.
#[must_use]
pub fn chatterbox_session_event_reply_to_llsd(event: &Event) -> Llsd {
    let Event::ChatSessionEventReply {
        session_id,
        success,
        event,
        error,
    } = event
    else {
        return Llsd::Undef;
    };
    llsd_map(vec![
        ("session_id", Llsd::Uuid(*session_id)),
        ("success", Llsd::Boolean(*success)),
        ("event", Llsd::String(event.clone())),
        ("error", Llsd::String(error.clone())),
    ])
}

/// Decodes a `ForceCloseChatterBoxSession` CAPS event body
/// (`LLViewerForceCloseChatterBoxSession`, `llimview.cpp:4957`):
/// `{ session_id, reason }`.
pub(crate) fn force_close_chatterbox_session_from_llsd(body: &Llsd) -> Event {
    Event::ChatSessionForceClosed {
        session_id: uuid_member_lenient(body, "session_id"),
        reason: string_member(body, "reason"),
    }
}

/// Serializes an [`Event::ChatSessionStarted`] as a `ChatterBoxSessionStartReply`
/// event body (inverse of `chatterbox_session_start_reply_from_llsd`), matching
/// the shape OpenSim's event-queue handler writes: the name / voice flag nested
/// under `session_info` on success, a top-level `error` otherwise.
#[must_use]
pub fn chatterbox_session_start_reply_to_llsd(event: &Event) -> Llsd {
    let Event::ChatSessionStarted {
        temp_session_id,
        session_id,
        success,
        session_name,
        voice_enabled,
        error,
    } = event
    else {
        return Llsd::Undef;
    };
    let mut members = vec![
        ("session_id", Llsd::Uuid(session_id.get())),
        ("temp_session_id", Llsd::Uuid(temp_session_id.get())),
        ("success", Llsd::Boolean(*success)),
    ];
    if *success {
        members.push((
            "session_info",
            llsd_map(vec![
                ("session_name", Llsd::String(session_name.clone())),
                ("voice_enabled", Llsd::Boolean(*voice_enabled)),
            ]),
        ));
    } else {
        members.push(("error", Llsd::String(error.clone())));
    }
    llsd_map(members)
}

/// The LLSD-XML body of an offline group-invitation response — the `{ "group":
/// <uuid> }` payload the reference `response_group_invitation_coro` POSTs to the
/// `AcceptGroupInvite` / `DeclineGroupInvite` capability. This is the modern
/// reply path for an invitation that arrived while the agent was **offline**
/// (a null IM session id); an online invitation is answered over UDP by
/// [`Session::accept_group_invitation`](crate::Session::accept_group_invitation)
/// instead. The cap chosen (accept vs decline) is the whole difference; the body
/// is identical.
#[must_use]
pub fn group_invite_response_body(group_id: GroupKey) -> String {
    llsd_map(vec![("group", Llsd::Uuid(group_id.uuid()))]).to_llsd_xml()
}

/// The `GroupAPIv1` URL for `group`'s ban list: `{cap_url}?group_id=<group>`,
/// for the GET that reads it and the POST that changes it (the reference
/// `getGroupBanRequestCoro` / `postGroupBanRequestCoro`).
#[must_use]
pub fn group_bans_url(cap_url: &str, group: GroupKey) -> String {
    format!("{cap_url}?group_id={}", group.uuid())
}

/// The LLSD-XML body of a `GroupAPIv1` POST that bans, or lifts the bans of,
/// `agents`: `{ ban_action, ban_ids: [<agent>…] }`.
#[must_use]
pub fn group_ban_request_body(action: GroupBanAction, agents: &[AgentKey]) -> String {
    llsd_map(vec![
        ("ban_action", Llsd::Integer(action.to_i32())),
        (
            "ban_ids",
            Llsd::Array(
                agents
                    .iter()
                    .map(|agent| Llsd::Uuid(agent.uuid()))
                    .collect(),
            ),
        ),
    ])
    .to_llsd_xml()
}

/// Decodes a `GroupAPIv1` ban list — `{ group_id, ban_list: { <agent>: {
/// ban_date } } }` — into [`Event::GroupBans`]; `None` for an answer that is
/// no ban list. Second Life writes the `group_id` as a string, not an LLSD
/// uuid (`book/src/gridspec/groups.md` § Bans); either is read. An entry whose
/// key is no id is skipped.
pub(crate) fn group_bans_from_caps_llsd(body: &Llsd) -> Option<Event> {
    let group_id = GroupKey::from(match body.get("group_id")? {
        Llsd::Uuid(id) => *id,
        Llsd::String(text) => Uuid::parse_str(text).ok()?,
        _ => return None,
    });
    let Some(Llsd::Map(list)) = body.get("ban_list") else {
        return None;
    };
    let mut bans: Vec<GroupBan> = list
        .iter()
        .filter_map(|(agent, entry)| {
            let agent_id = AgentKey::from(Uuid::parse_str(agent).ok()?);
            let ban_date = match entry.get("ban_date") {
                Some(Llsd::Date(date) | Llsd::String(date)) => Some(date.clone()),
                _ => None,
            };
            Some(GroupBan { agent_id, ban_date })
        })
        .collect();
    bans.sort_by_key(|ban| ban.agent_id.uuid());
    Some(Event::GroupBans { group_id, bans })
}

/// The URL that answers a friendship offer kept while the agent was offline:
/// `{cap_url}?from=<offerer>` for the [`DeclineFriendship`](crate::CAP_DECLINE_FRIENDSHIP)
/// DELETE, and with `&agent_name="<name>"` (the accepter's own legacy name,
/// percent-escaped) for the [`AcceptFriendship`](crate::CAP_ACCEPT_FRIENDSHIP)
/// POST — the reference `accept_friendship_coro` / `decline_friendship_coro`.
#[must_use]
pub fn friendship_answer_url(cap_url: &str, from: FriendKey, agent_name: Option<&str>) -> String {
    let mut url = format!("{cap_url}?from={}", from.uuid());
    if let Some(name) = agent_name {
        url.push_str("&agent_name=%22");
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                url.push(char::from(byte));
            } else {
                url.push('%');
                for nibble in [byte >> 4, byte & 0x0f] {
                    if let Some(digit) = char::from_digit(u32::from(nibble), 16) {
                        url.push(digit.to_ascii_uppercase());
                    }
                }
            }
        }
        url.push_str("%22");
    }
    url
}

/// The LLSD-XML body of a `CopyInventoryFromNotecard` capability POST — the
/// `{notecard-id, object-id, item-id, folder-id, callback-id}` payload the
/// reference `copy_inventory_from_notecard` (`llviewerinventory.cpp`) posts to
/// copy an item embedded in a notecard into the agent's inventory. A nil
/// `object-id` names an agent-inventory notecard (no holding prim); a nil
/// `folder-id` lets the simulator pick the system folder for the item's type.
#[must_use]
pub fn copy_inventory_from_notecard_body(
    notecard_id: InventoryKey,
    object_id: Option<ObjectKey>,
    item_id: InventoryKey,
    folder_id: Option<InventoryFolderKey>,
) -> String {
    llsd_map(vec![
        ("notecard-id", Llsd::Uuid(notecard_id.uuid())),
        (
            "object-id",
            Llsd::Uuid(object_id.map_or_else(Uuid::nil, |key| key.uuid())),
        ),
        ("item-id", Llsd::Uuid(item_id.uuid())),
        (
            "folder-id",
            Llsd::Uuid(folder_id.map_or_else(Uuid::nil, |key| key.uuid())),
        ),
        // The reference sends a per-request callback id used only to route the
        // upload-complete UI callback; we do not track one, so 0 is fine.
        ("callback-id", Llsd::Integer(0)),
    ])
    .to_llsd_xml()
}

/// A parsed `CopyInventoryFromNotecard` capability request — the simulator
/// view of [`copy_inventory_from_notecard_body`]. A nil `object-id` /
/// `folder-id` is normalised to `None` (an agent-inventory notecard / a
/// server-picked system folder), mirroring the builder's `Option` inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopyInventoryFromNotecardRequest {
    /// The notecard holding the embedded item.
    pub notecard: InventoryKey,
    /// The in-world object holding the notecard, or `None` for an
    /// agent-inventory notecard.
    pub object: Option<ObjectKey>,
    /// The embedded item to copy.
    pub item: InventoryKey,
    /// The destination folder, or `None` to let the simulator pick the system
    /// folder for the item's type.
    pub folder: Option<InventoryFolderKey>,
}

/// Parses a `CopyInventoryFromNotecard` capability request from its decoded
/// LLSD body — the inverse of [`copy_inventory_from_notecard_body`]. Lenient:
/// absent ids default to nil (and nil `object-id`/`folder-id` fold to `None`).
pub(crate) fn parse_copy_inventory_from_notecard(body: &Llsd) -> CopyInventoryFromNotecardRequest {
    let uuid = |key: &str| body.get(key).and_then(Llsd::as_uuid).unwrap_or_default();
    let non_nil = |id: Uuid| (!id.is_nil()).then_some(id);
    CopyInventoryFromNotecardRequest {
        notecard: InventoryKey::from(uuid("notecard-id")),
        object: non_nil(uuid("object-id")).map(ObjectKey::from),
        item: InventoryKey::from(uuid("item-id")),
        folder: non_nil(uuid("folder-id")).map(InventoryFolderKey::from),
    }
}

/// Decodes the agent roster carried by a `ChatSessionRequest` `"accept
/// invitation"` reply into the participant agent ids. Handles both the modern
/// `agent_info` map (whose keys are the agent uuids) and the deprecated `agents`
/// array (Firestorm `LLIMSpeakerMgr::setSpeakers`, `llspeakers.cpp:687`). OpenSim
/// stubs the cap (the reply is a bare `<llsd>true</llsd>`), so this yields an
/// empty roster there.
pub(crate) fn chat_session_roster_from_llsd(body: &Llsd) -> Vec<AgentKey> {
    if let Some(Llsd::Map(agents)) = body.get("agent_info") {
        return agents
            .keys()
            .filter_map(|key| Uuid::parse_str(key).ok())
            .map(AgentKey::from)
            .collect();
    }
    if let Some(Llsd::Array(agents)) = body.get("agents") {
        return agents
            .iter()
            .filter_map(Llsd::as_uuid)
            .map(AgentKey::from)
            .collect();
    }
    Vec::new()
}

/// Serializes a chat-session roster as a `ChatSessionRequest` `"accept
/// invitation"` reply body — the inverse of `chat_session_roster_from_llsd`,
/// for the server side of the cap. Emits the modern `agent_info` map keyed by
/// agent uuid; the per-agent info maps are empty (the client reads only the
/// keys — voice/moderator flags are out of scope for this serializer). Like
/// the grid's, the reply names no session: the client's runtime carries the
/// session it posted for to the reply.
#[must_use]
pub fn chat_session_roster_to_llsd(participants: &[AgentKey]) -> Llsd {
    let agent_info = participants
        .iter()
        .map(|agent| (agent.uuid().to_string(), llsd_map(Vec::new())))
        .collect();
    llsd_map(vec![("agent_info", Llsd::Map(agent_info))])
}

/// Decodes a `ChatSessionRequest` `"fetch history"` reply into the session's
/// server-side backlog, oldest-first as the server sends it. Accepts either the
/// bare LLSD array the wire carries or the array under a `history` member.
/// Each record is a map `{ from, from_id, message, num, time }` (Firestorm
/// `chatterBoxHistoryCoro`, `llimview.cpp:835`); the `num` index is ignored
/// (order is positional) and `time` may arrive as an integer **or a real** —
/// both decode ([`epoch_member`]). Non-map records are skipped; a non-array
/// body decodes to an empty backlog.
pub(crate) fn session_history_from_llsd(body: &Llsd) -> Vec<ServerHistoryMessage> {
    let records = body
        .as_array()
        .or_else(|| body.get("history").and_then(Llsd::as_array))
        .unwrap_or_default();
    records
        .iter()
        .filter_map(session_history_message_from_record)
        .collect()
}

/// Decodes one `fetch history` record map into a [`ServerHistoryMessage`];
/// returns `None` for a non-map element.
fn session_history_message_from_record(record: &Llsd) -> Option<ServerHistoryMessage> {
    if !matches!(record, Llsd::Map(_)) {
        return None;
    }
    Some(ServerHistoryMessage {
        sender: AgentKey::from(uuid_member_lenient(record, "from_id")),
        sender_name: string_member(record, "from"),
        text: string_member(record, "message"),
        timestamp: epoch_member(record, "time"),
    })
}

/// Serializes a session's server-side backlog as a `ChatSessionRequest`
/// `"fetch history"` reply body — the inverse of `session_history_from_llsd`,
/// for the server side of the cap. Emits the bare LLSD array the wire carries
/// (the `history` wrapper is the client runtime's routing envelope, not a wire
/// shape), oldest-first in the given order. Each record is
/// `{ from, from_id, message, num, time }`; `num` is the positional index and
/// `time` is emitted only for a message with a known timestamp (the parser's
/// `epoch_member` decodes an absent member to `None`).
#[must_use]
pub fn session_history_to_llsd(history: &[ServerHistoryMessage]) -> Llsd {
    let records = history
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let mut entries = vec![
                ("from", Llsd::String(message.sender_name.clone())),
                ("from_id", Llsd::Uuid(message.sender.uuid())),
                ("message", Llsd::String(message.text.clone())),
                (
                    "num",
                    Llsd::Integer(i32::try_from(index).unwrap_or(i32::MAX)),
                ),
            ];
            if let Some(timestamp) = message.timestamp {
                entries.push(("time", u32_to_llsd(timestamp)));
            }
            llsd_map(entries)
        })
        .collect();
    Llsd::Array(records)
}

/// Reads a Unix-epoch map member that Second Life sends as an LLSD integer
/// **or real** (the `fetch history` `time` field arrives as `r1.66501e+09`;
/// the reference reads it with `.asInteger()`, `llimview.cpp:836`). Absent,
/// zero, negative, or non-finite values decode to `None`.
fn epoch_member(map: &Llsd, key: &str) -> Option<u32> {
    let value = map.get(key)?;
    let seconds = match value.as_i32() {
        Some(int) => u32::try_from(int).ok()?,
        None => {
            let real = value.as_f64()?;
            if !real.is_finite() || real < 0.0 || real > f64::from(u32::MAX) {
                return None;
            }
            epoch_f64_to_u32(real)
        }
    };
    crate::types::optional_u32_from_wire(seconds)
}

/// Narrows a finite, range-checked (`0.0..=u32::MAX`) epoch real to the `u32`
/// seconds value it encodes. The caller ([`epoch_member`]) has already done the
/// range guard, so the truncation is exact for any epoch the grid can send.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a fetch-history epoch is a whole-second u32 value widened to an LLSD real; \
              the caller range-checks before narrowing"
)]
const fn epoch_f64_to_u32(seconds: f64) -> u32 {
    seconds as u32
}

/// Reads a non-empty string from an LLSD map member, or `None` when the member is
/// absent, the wrong kind, or the empty string (the grid's "unset" sentinel).
fn optional_string_member(map: &Llsd, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Llsd::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Decodes a [`VoiceChannelInfo`] from a session-voice LLSD map — either an
/// invitation's `voice` body or the `ChatSessionRequest "accept invitation"`
/// reply's `voice_channel_info` block. Reads the room `channel_uri` (a non-empty
/// `sip:` uri or a bare WebRTC channel id; an empty/garbled uri decodes to
/// `None`), the optional
/// per-channel `channel_credentials`, the `voice_server_type` backend tag, and the
/// SL `session_handle`. A map with none of these decodes to an empty
/// [`VoiceChannelInfo`] (the channel exists but its coordinates are not yet
/// known) — the caller still records `has_voice` from the map's presence.
pub(crate) fn voice_channel_info_from_llsd(map: &Llsd) -> VoiceChannelInfo {
    let channel_uri = map
        .get("channel_uri")
        .and_then(Llsd::as_str)
        .and_then(|uri| sl_wire::VoiceChannelUri::from_wire("channel_uri", uri).ok())
        .flatten();
    VoiceChannelInfo {
        channel_uri,
        channel_credentials: optional_string_member(map, "channel_credentials"),
        voice_server_type: optional_string_member(map, "voice_server_type"),
        session_handle: optional_string_member(map, "session_handle"),
    }
}

/// Decodes a `ChatterBoxSessionAgentListUpdates` CAPS event body into the session
/// id and what it says of each agent, as the reference reads it
/// (`LLIMSpeakerMgr::updateSpeakers`, `llspeakers.cpp:739`). The modern
/// `agent_updates` map is keyed by the agent uuid and carries a `transition`
/// (`"ENTER"` / `"LEAVE"`) and an `info` map (`can_voice_chat`, `is_moderator`,
/// `mutes { text, voice }`); only when it is absent is the old `updates` map
/// (agent uuid → transition string) read. Entries are in key order. Returns
/// `None` if the body carries neither map.
pub(crate) fn agent_list_updates_from_llsd(
    body: &Llsd,
) -> Option<(Uuid, Vec<ChatSessionAgentUpdate>)> {
    let session_id = uuid_member_lenient(body, "session_id");
    let transition_of = |text: &str| match text {
        "ENTER" => SessionTransition::Enter,
        "LEAVE" => SessionTransition::Leave,
        _other => SessionTransition::Unrecognised,
    };
    if let Some(Llsd::Map(updates)) = body.get("agent_updates") {
        let mut entries: Vec<ChatSessionAgentUpdate> = updates
            .iter()
            .filter_map(|(key, value)| {
                let agent = AgentKey::from(Uuid::parse_str(key).ok()?);
                let info = value.get("info");
                let flag =
                    |name: &str| info.and_then(|info| info.get(name)).and_then(Llsd::as_bool);
                let mute = |name: &str| {
                    info.and_then(|info| info.get("mutes"))
                        .and_then(|mutes| mutes.get(name))
                        .and_then(Llsd::as_bool)
                };
                Some(ChatSessionAgentUpdate {
                    agent,
                    transition: value
                        .get("transition")
                        .and_then(Llsd::as_str)
                        .map(transition_of),
                    can_voice_chat: flag("can_voice_chat"),
                    is_moderator: flag("is_moderator"),
                    text_muted: mute("text"),
                    voice_muted: mute("voice"),
                    legacy: false,
                })
            })
            .collect();
        entries.sort_by_key(|entry| entry.agent);
        return Some((session_id, entries));
    }
    let Some(Llsd::Map(updates)) = body.get("updates") else {
        return None;
    };
    let mut entries: Vec<ChatSessionAgentUpdate> = updates
        .iter()
        .filter_map(|(key, value)| {
            Some(ChatSessionAgentUpdate {
                agent: AgentKey::from(Uuid::parse_str(key).ok()?),
                transition: value.as_str().map(transition_of),
                can_voice_chat: None,
                is_moderator: None,
                text_muted: None,
                voice_muted: None,
                legacy: true,
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.agent);
    Some((session_id, entries))
}

/// Serializes a roster update as a `ChatterBoxSessionAgentListUpdates` CAPS
/// event body — the inverse of `agent_list_updates_from_llsd`, for the server
/// side of the event queue. An entry from `agent_updates` is keyed by the agent
/// uuid with its `transition` and an `info` map of the flags it states
/// (`can_voice_chat`, `is_moderator`, `mutes { text, voice }`), as Second Life
/// writes it (`group-chat` census); a `legacy` entry goes into the old
/// `updates` map as its bare transition. A flag the update does not state is
/// left out, so "present but text-only" and "left" stay apart.
#[must_use]
pub fn agent_list_updates_to_llsd(session_id: Uuid, updates: &[ChatSessionAgentUpdate]) -> Llsd {
    let transition_text = |transition: SessionTransition| match transition {
        SessionTransition::Enter => "ENTER",
        SessionTransition::Leave => "LEAVE",
        SessionTransition::Unrecognised => "",
    };
    let mut agent_updates = HashMap::new();
    let mut old_updates = HashMap::new();
    for update in updates {
        let key = update.agent.uuid().to_string();
        if update.legacy {
            if let Some(transition) = update.transition {
                old_updates.insert(key, Llsd::String(transition_text(transition).to_owned()));
            }
            continue;
        }
        let mut info = Vec::new();
        if let Some(can_voice) = update.can_voice_chat {
            info.push(("can_voice_chat", Llsd::Boolean(can_voice)));
        }
        if let Some(moderator) = update.is_moderator {
            info.push(("is_moderator", Llsd::Boolean(moderator)));
        }
        let mut mutes = Vec::new();
        if let Some(text) = update.text_muted {
            mutes.push(("text", Llsd::Boolean(text)));
        }
        if let Some(voice) = update.voice_muted {
            mutes.push(("voice", Llsd::Boolean(voice)));
        }
        if !mutes.is_empty() {
            info.push(("mutes", llsd_map(mutes)));
        }
        let mut entry = vec![("info", llsd_map(info))];
        if let Some(transition) = update.transition {
            entry.push((
                "transition",
                Llsd::String(transition_text(transition).to_owned()),
            ));
        }
        agent_updates.insert(key, llsd_map(entry));
    }
    let mut body = vec![("session_id", Llsd::Uuid(session_id))];
    if !agent_updates.is_empty() || old_updates.is_empty() {
        body.push(("agent_updates", Llsd::Map(agent_updates)));
    }
    if !old_updates.is_empty() {
        body.push(("updates", Llsd::Map(old_updates)));
    }
    llsd_map(body)
}

/// Reads a region-local position from an LLSD map's `position` member, encoded
/// as a `[x, y, z]` real array (how the simulator encodes an LLSD `Vector3`).
/// Defaults each missing component to `0.0`.
pub(crate) fn llsd_position(map: &Llsd) -> RegionCoordinates {
    map.get("position").and_then(Llsd::as_array).map_or_else(
        || RegionCoordinates::new(0.0, 0.0, 0.0),
        |array| {
            RegionCoordinates::new(
                array.first().and_then(Llsd::as_f32).unwrap_or(0.0),
                array.get(1).and_then(Llsd::as_f32).unwrap_or(0.0),
                array.get(2).and_then(Llsd::as_f32).unwrap_or(0.0),
            )
        },
    )
}

/// Reads a `u64` from an LLSD value that may be an 8-byte big-endian binary
/// element (how OpenSim encodes `U64` region handles), an integer, or a
/// decimal/hex string.
pub(crate) fn llsd_u64(value: &Llsd) -> u64 {
    match value {
        Llsd::Binary(bytes) if bytes.len() >= 8 => bytes
            .iter()
            .take(8)
            .fold(0u64, |acc, &byte| (acc << 8) | u64::from(byte)),
        Llsd::String(s) => {
            let trimmed = s.trim().trim_start_matches("0x");
            u64::from_str_radix(trimmed, 16)
                .ok()
                .or_else(|| s.trim().parse().ok())
                .unwrap_or(0)
        }
        Llsd::Integer(i) => u64::try_from(*i).unwrap_or(0),
        _ => 0,
    }
}

/// Decodes the CAPS event-queue `AgentGroupDataUpdate` event (the modern
/// delivery of the agent's group memberships) into [`Event::GroupMemberships`].
/// The LLSD mirrors the UDP message: a `GroupData` array of per-group maps.
pub(crate) fn group_memberships_from_caps_llsd(body: &Llsd) -> Option<Event> {
    // The sim sometimes double-wraps the payload in a nested `body`.
    let body = body.get("body").unwrap_or(body);
    let groups = body.get("GroupData").and_then(Llsd::as_array)?;
    let memberships = groups
        .iter()
        .filter_map(|group| {
            let group_id = group.get("GroupID").and_then(Llsd::as_uuid)?;
            Some(GroupMembership {
                group_id: GroupKey::from(group_id),
                group_powers: group.get("GroupPowers").map_or(0, llsd_u64),
                accept_notices: group
                    .get("AcceptNotices")
                    .and_then(Llsd::as_bool)
                    .unwrap_or(false),
                group_insignia_id: TextureKey::from(
                    group
                        .get("GroupInsigniaID")
                        .and_then(Llsd::as_uuid)
                        .unwrap_or_else(Uuid::nil),
                ),
                contribution: crate::types::land_area_from_wire(
                    "Contribution",
                    group
                        .get("Contribution")
                        .and_then(Llsd::as_i32)
                        .unwrap_or(0),
                )
                .ok()?,
                group_name: group
                    .get("GroupName")
                    .and_then(Llsd::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    Some(Event::GroupMemberships(memberships))
}

/// Decodes a `GroupMemberData` capability response into [`Event::GroupMembers`].
/// The LLSD is `{ group_id, members: { <id>: {...} }, titles: [...],
/// defaults: { default_powers } }`; per-member fields fall back to the defaults.
pub(crate) fn group_members_from_caps_llsd(body: &Llsd) -> Option<Event> {
    let group_id = body.get("group_id").and_then(Llsd::as_uuid)?;
    let Llsd::Map(members) = body.get("members")? else {
        return None;
    };
    let titles = body.get("titles").and_then(Llsd::as_array);
    let default_title = titles
        .and_then(|t| t.first())
        .and_then(Llsd::as_str)
        .unwrap_or_default();
    let default_powers = body
        .get("defaults")
        .and_then(|d| d.get("default_powers"))
        .map_or(0, llsd_u64);

    let mut roster: Vec<GroupMember> = members
        .iter()
        .filter_map(|(member_id, info)| {
            let agent_id = AgentKey::from(Uuid::parse_str(member_id).ok()?);
            let title = info
                .get("title")
                .and_then(Llsd::as_i32)
                .and_then(|index| titles?.get(usize::try_from(index).ok()?))
                .and_then(Llsd::as_str)
                .unwrap_or(default_title)
                .to_owned();
            Some(GroupMember {
                agent_id,
                contribution: crate::types::land_area_from_wire(
                    "donated_square_meters",
                    info.get("donated_square_meters")
                        .and_then(Llsd::as_i32)
                        .unwrap_or(0),
                )
                .ok()?,
                online_status: info
                    .get("last_login")
                    .and_then(Llsd::as_str)
                    .unwrap_or("unknown")
                    .to_owned(),
                agent_powers: info.get("powers").map_or(default_powers, llsd_u64),
                title,
                is_owner: info.get("owner").is_some(),
            })
        })
        .collect();
    // The members map is unordered; sort by id for deterministic output.
    roster.sort_by_key(|member| member.agent_id.uuid());
    let member_count = i32::try_from(roster.len()).unwrap_or(i32::MAX);
    Some(Event::GroupMembers {
        group_id: GroupKey::from(group_id),
        request_id: Uuid::nil(),
        member_count,
        members: roster,
    })
}

/// Parses a `FetchInventoryDescendents2` CAPS response body into one
/// [`Event::InventoryDescendents`] per returned folder. The HTTP response shape
/// differs from the UDP `InventoryDescendents`, but yields the same value types.
/// Nil-id placeholder folders/items (which OpenSim emits) are skipped, matching
/// the UDP fold and `bulk_update_inventory_from_llsd`.
pub(crate) fn inventory_descendents_from_llsd(body: &Llsd) -> Vec<Event> {
    let Some(folders) = body.get("folders").and_then(Llsd::as_array) else {
        return Vec::new();
    };
    folders
        .iter()
        .map(|folder| {
            let categories = folder
                .get("categories")
                .and_then(Llsd::as_array)
                .unwrap_or(&[]);
            let items = folder.get("items").and_then(Llsd::as_array).unwrap_or(&[]);
            Event::InventoryDescendents {
                folder_id: InventoryFolderKey::from(uuid_member_lenient(folder, "folder_id")),
                version: i32_member(folder, "version"),
                descendents: i32_member(folder, "descendents"),
                folders: categories
                    .iter()
                    .map(inventory_folder_from_llsd)
                    .filter(|folder| !folder.folder_id.uuid().is_nil())
                    .collect(),
                items: items
                    .iter()
                    .filter_map(inventory_item_from_llsd)
                    .filter(|item| !item.item_id.uuid().is_nil())
                    .collect(),
            }
        })
        .collect()
}

/// Parses a `BulkUpdateInventory` CAPS event-queue body (`AgentData` /
/// `FolderData` / `ItemData` arrays of `CamelCase`-keyed maps, mirroring the UDP
/// message blocks) into its transaction id, folders, and items. Returns `None`
/// if the body is not a `BulkUpdateInventory` map. Nil-id placeholder folders
/// (which OpenSim emits) are skipped.
pub(crate) fn bulk_update_inventory_from_llsd(
    body: &Llsd,
) -> Option<(Uuid, Vec<InventoryFolder>, Vec<InventoryItem>)> {
    let transaction_id = body
        .get("AgentData")
        .and_then(Llsd::as_array)
        .and_then(<[Llsd]>::first)
        .map_or_else(Uuid::nil, |agent| uuid_member(agent, "TransactionID"));
    let folders = body
        .get("FolderData")
        .and_then(Llsd::as_array)
        .unwrap_or(&[])
        .iter()
        .map(|folder| InventoryFolder {
            folder_id: InventoryFolderKey::from(uuid_member(folder, "FolderID")),
            parent_id: crate::types::optional_key_from_wire(uuid_member(folder, "ParentID")),
            name: string_member(folder, "Name"),
            folder_type: i8::try_from(i32_member(folder, "Type")).unwrap_or(-1),
            version: 0,
        })
        .filter(|folder| !folder.folder_id.uuid().is_nil())
        .collect();
    let items = body
        .get("ItemData")
        .and_then(Llsd::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(bulk_update_item_from_llsd)
        .filter(|item| !item.item_id.uuid().is_nil())
        .collect();
    Some((transaction_id, folders, items))
}

/// Builds an [`InventoryItem`] from a `BulkUpdateInventory` CAPS `ItemData`
/// entry (`CamelCase` keys, flat — permissions are not nested as in AIS).
///
/// The five permission masks and `Flags` are `U32` template fields, and an
/// LLSD-carried `U32` is a **4-byte big-endian binary** element, not an integer
/// (the reference's `ll_U32_from_sd`; OpenSim's `LLSDxmlEncode2.AddElem(name,
/// uint)` writes the same). Reading them as integers yielded 0 for every mask,
/// so an item the grid pushed — a copy taken out of a notecard, a give, a
/// paste — landed in the tree reading "(no copy) (no modify) (no transfer)"
/// however full its permissions actually were. [`u32_member`] takes either form.
pub(crate) fn bulk_update_item_from_llsd(item: &Llsd) -> Option<InventoryItem> {
    Some(InventoryItem {
        item_id: InventoryKey::from(uuid_member(item, "ItemID")),
        folder_id: InventoryFolderKey::from(uuid_member(item, "FolderID")),
        name: string_member(item, "Name"),
        description: string_member(item, "Description"),
        asset_id: uuid_member(item, "AssetID"),
        item_type: i8::try_from(i32_member(item, "Type")).unwrap_or(-1),
        inv_type: i8::try_from(i32_member(item, "InvType")).unwrap_or(-1),
        flags: u32_member(item, "Flags"),
        sale_type: u8::try_from(i32_member(item, "SaleType")).unwrap_or(0),
        sale_price: crate::types::linden_price_from_wire(
            i32_member(item, "SaleType") != 0,
            "SalePrice",
            i32_member(item, "SalePrice"),
        )
        .ok()?,
        creation_date: i32_member(item, "CreationDate"),
        owner: crate::types::inventory_owner_from_wire(
            uuid_member(item, "OwnerID"),
            uuid_member(item, "GroupID"),
            item.get("GroupOwned")
                .and_then(Llsd::as_bool)
                .unwrap_or(false),
        ),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(uuid_member(item, "CreatorID")),
        group: crate::types::group_from_wire(uuid_member(item, "GroupID")),
        permissions: Permissions5 {
            base: Permissions::from_bits(u32_member(item, "BaseMask")),
            owner: Permissions::from_bits(u32_member(item, "OwnerMask")),
            group: Permissions::from_bits(u32_member(item, "GroupMask")),
            everyone: Permissions::from_bits(u32_member(item, "EveryoneMask")),
            next_owner: Permissions::from_bits(u32_member(item, "NextOwnerMask")),
        },
    })
}

/// Parses an AIS3 (`InventoryAPIv3`) response into the folders and items it
/// carries. AIS embeds the affected objects under `_embedded` as uuid-keyed maps
/// (`categories`, `items`, `links`), and a single-object fetch returns the object
/// at the top level. Both are gathered, reusing the AIS-shaped folder/item
/// decoders ([`inventory_folder_from_llsd`] / [`inventory_item_from_llsd`]).
pub(crate) fn ais_inventory_update_from_llsd(
    body: &Llsd,
) -> (Vec<InventoryFolder>, Vec<InventoryItem>) {
    let mut folders = Vec::new();
    let mut items = Vec::new();
    // Top-level single object (e.g. a GET /item/<id> or GET /category/<id>).
    if body.get("item_id").is_some() {
        items.extend(inventory_item_from_llsd(body));
    }
    if body.get("category_id").is_some() {
        folders.push(inventory_folder_from_llsd(body));
    }
    // Embedded objects (the affected set of a create/update/move, or the
    // contents of a fetched folder).
    gather_ais_embedded(body, &mut folders, &mut items);
    folders.retain(|folder| !folder.folder_id.uuid().is_nil());
    items.retain(|item| !item.item_id.uuid().is_nil());
    (folders, items)
}

/// Parses the reply to an AIS3 folder **fetch** (`GET /category/<id>/children`)
/// into one [`Event::InventoryDescendents`] per folder the listing opened: the
/// fetched folder first, then — for a `depth` above zero — every sub-folder the
/// listing went into, each before its own.
///
/// The fetched folder's own fields sit at the top level (`category_id`,
/// `version`) and its contents under `_embedded` (`categories`, `items`,
/// `links`), a sub-folder's contents nested inside that sub-folder's map. A
/// sub-folder carrying no `_embedded` was not opened and yields no event, so it
/// stays unloaded. AIS states no descendent count; like the reference
/// (`AISUpdate::parseDescendentCount`) it is the number of entries the listing
/// names. Links count as items, as the descendents capabilities list them.
pub(crate) fn ais_folder_listing_from_llsd(body: &Llsd) -> Vec<Event> {
    let mut events = Vec::new();
    collect_ais_listing(body, &mut events);
    events
}

/// Appends the [`Event::InventoryDescendents`] of `folder` — when its listing
/// was opened — and then of every opened sub-folder (see
/// [`ais_folder_listing_from_llsd`]).
fn collect_ais_listing(folder: &Llsd, events: &mut Vec<Event>) {
    let Some(embedded) = folder.get("_embedded") else {
        return;
    };
    let folder_id = InventoryFolderKey::from(uuid_member_lenient(folder, "category_id"));
    if folder_id.uuid().is_nil() {
        return;
    }
    let categories: Vec<&Llsd> = embedded
        .get("categories")
        .and_then(Llsd::as_map)
        .map(|map| map.values().collect())
        .unwrap_or_default();
    let mut items: Vec<InventoryItem> = Vec::new();
    for key in ["items", "links"] {
        if let Some(map) = embedded.get(key).and_then(Llsd::as_map) {
            items.extend(map.values().filter_map(inventory_item_from_llsd));
        }
    }
    items.retain(|item| !item.item_id.uuid().is_nil());
    let folders: Vec<InventoryFolder> = categories
        .iter()
        .map(|category| inventory_folder_from_llsd(category))
        .filter(|child| !child.folder_id.uuid().is_nil())
        .collect();
    let descendents = i32::try_from(folders.len().saturating_add(items.len())).unwrap_or(i32::MAX);
    events.push(Event::InventoryDescendents {
        folder_id,
        version: i32_member(folder, "version"),
        descendents,
        folders,
        items,
    });
    for category in categories {
        collect_ais_listing(category, events);
    }
}

/// Folds one `_embedded` block — and every `_embedded` block nested inside the
/// categories it lists — into the flat folder / item accumulators.
///
/// The recursion is what a children fetch needs: AIS3 nests a listing one level
/// per level of depth, so a `?depth=` above zero puts a sub-folder's contents
/// inside *that folder's* map rather than beside it. Reading only the outermost
/// block would see the first level of a recursive fetch and silently drop the
/// rest.
fn gather_ais_embedded(
    body: &Llsd,
    folders: &mut Vec<InventoryFolder>,
    items: &mut Vec<InventoryItem>,
) {
    let Some(embedded) = body.get("_embedded") else {
        return;
    };
    if let Some(categories) = embedded.get("categories").and_then(Llsd::as_map) {
        for category in categories.values() {
            folders.push(inventory_folder_from_llsd(category));
            gather_ais_embedded(category, folders, items);
        }
    }
    if let Some(embedded_items) = embedded.get("items").and_then(Llsd::as_map) {
        items.extend(embedded_items.values().filter_map(inventory_item_from_llsd));
    }
    if let Some(links) = embedded.get("links").and_then(Llsd::as_map) {
        items.extend(links.values().filter_map(inventory_item_from_llsd));
    }
}

/// The `_updated_category_versions` map of an AIS3 mutation reply: each affected
/// folder's id paired with its new version. Second Life returns it on every
/// create / move / remove (including a Current Outfit Folder link removal, whose
/// reply carries no removed item), and the reference viewer uses it to re-fetch
/// those folders so the local model reconverges with authoritative server state —
/// the piece our optimistic caching cannot mirror. Keys are folder UUIDs (encoded
/// as LLSD strings), values the integer versions; nil / unparsable keys are
/// dropped.
pub(crate) fn ais_updated_category_versions(body: &Llsd) -> Vec<(InventoryFolderKey, i32)> {
    let Some(map) = body
        .get("_updated_category_versions")
        .and_then(Llsd::as_map)
    else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(key, value)| {
            let uuid = Uuid::parse_str(key.trim()).ok()?;
            (!uuid.is_nil()).then(|| (InventoryFolderKey::from(uuid), value.as_i32().unwrap_or(0)))
        })
        .collect()
}

/// Parses the synchronous `CreateInventoryCategory` reply
/// (`{ folder_id, name, parent_id, type }`) into the created folder.
pub(crate) fn created_category_from_llsd(body: &Llsd) -> Option<InventoryFolder> {
    let folder_id = uuid_member(body, "folder_id");
    if folder_id.is_nil() {
        return None;
    }
    Some(InventoryFolder {
        folder_id: InventoryFolderKey::from(folder_id),
        parent_id: crate::types::optional_key_from_wire(uuid_member(body, "parent_id")),
        name: string_member(body, "name"),
        folder_type: i8::try_from(i32_member(body, "type")).unwrap_or(-1),
        version: 1,
    })
}

/// Builds an [`InventoryFolder`] from a CAPS `categories` entry.
///
/// The ids are read leniently: OpenSim's `FetchInventoryDescendents2` encodes the
/// nested `category_id` / `parent_id` as LLSD `uuid`, but Second Life encodes them
/// as LLSD `string` (only the top-level folder envelope uses `uuid`), so a strict
/// `uuid` read would coerce every Second Life sub-folder id to nil and the caller
/// would drop it as a placeholder — silently losing the whole sub-tree.
pub(crate) fn inventory_folder_from_llsd(category: &Llsd) -> InventoryFolder {
    InventoryFolder {
        folder_id: InventoryFolderKey::from(uuid_member_lenient(category, "category_id")),
        parent_id: crate::types::optional_key_from_wire(uuid_member_lenient(category, "parent_id")),
        name: string_member(category, "name"),
        folder_type: i8::try_from(i32_member(category, "type_default")).unwrap_or(-1),
        version: i32_member(category, "version"),
    }
}

/// Builds an [`InventoryItem`] from a CAPS `items` entry (with nested
/// `permissions` and `sale_info` maps).
///
/// The ids are read leniently for the same reason as
/// [`inventory_folder_from_llsd`]: Second Life encodes the item's `item_id` /
/// `parent_id` / `asset_id` (and the nested permission ids) as LLSD `string`,
/// OpenSim as LLSD `uuid`; a strict read would nil every Second Life item id and
/// the caller would drop the entire folder's contents.
///
/// A link's target is its `asset_id`, but an AIS3 body states it as
/// `linked_id` instead, which the reference reads into the same field
/// (`LLInventoryItem::fromLLSD`). Read only as `asset_id`, every link Second
/// Life's `InventoryAPIv3` lists — the whole Current Outfit Folder — named no
/// target.
pub(crate) fn inventory_item_from_llsd(item: &Llsd) -> Option<InventoryItem> {
    let permissions = item.get("permissions");
    let sale_info = item.get("sale_info");
    // A `U32` on the wire, and an LLSD writer may send one as a 4-byte
    // big-endian **binary** element rather than an integer — read tolerantly, as
    // the reference's `ll_U32_from_sd` does. The descendents body this parser
    // usually sees carries integers, which is why reading them as `i32` worked
    // for as long as it did; the same fields in the event queue's
    // `BulkUpdateInventory` are binary, and an item read through *this* path
    // from any such writer had every permission it owns silently zeroed.
    let perm = |key: &str| permissions.map_or(0, |p| u32_member(p, key));
    let perm_uuid = |key: &str| permissions.map_or_else(Uuid::nil, |p| uuid_member_lenient(p, key));
    Some(InventoryItem {
        item_id: InventoryKey::from(uuid_member_lenient(item, "item_id")),
        folder_id: InventoryFolderKey::from(uuid_member_lenient(item, "parent_id")),
        name: string_member(item, "name"),
        description: string_member(item, "desc"),
        asset_id: if item.get("linked_id").is_some() {
            uuid_member_lenient(item, "linked_id")
        } else {
            uuid_member_lenient(item, "asset_id")
        },
        item_type: i8::try_from(i32_member(item, "type")).unwrap_or(-1),
        inv_type: i8::try_from(i32_member(item, "inv_type")).unwrap_or(-1),
        flags: u32_member(item, "flags"),
        sale_type: sale_info.map_or(0, |s| u8::try_from(i32_member(s, "sale_type")).unwrap_or(0)),
        sale_price: crate::types::linden_price_from_wire(
            sale_info.map_or(0, |s| i32_member(s, "sale_type")) != 0,
            "sale_price",
            sale_info.map_or(0, |s| i32_member(s, "sale_price")),
        )
        .ok()?,
        creation_date: i32_member(item, "created_at"),
        owner: crate::types::inventory_owner_from_wire(
            perm_uuid("owner_id"),
            perm_uuid("group_id"),
            permissions
                .and_then(|p| p.get("is_owner_group"))
                .and_then(Llsd::as_bool)
                .unwrap_or(false),
        ),
        last_owner_id: perm_uuid("last_owner_id"),
        creator_id: AgentKey::from(perm_uuid("creator_id")),
        group: crate::types::group_from_wire(perm_uuid("group_id")),
        permissions: Permissions5 {
            base: Permissions::from_bits(perm("base_mask")),
            owner: Permissions::from_bits(perm("owner_mask")),
            group: Permissions::from_bits(perm("group_mask")),
            everyone: Permissions::from_bits(perm("everyone_mask")),
            next_owner: Permissions::from_bits(perm("next_owner_mask")),
        },
    })
}

// ---------------------------------------------------------------------------
// CAPS event serializers (#59 / Tier F): the server direction of the CAPS
// event-queue and HTTP-capability bodies. Each `*_to_llsd` below is the
// element-by-element inverse of the matching `*_from_llsd` parser above — a
// simulator / grid-service uses them to *produce* the LLSD bodies the client
// decodes, so an `Llsd` round-trips back to an equal decoded value. The
// top-level encoders are exported `pub` (terrain-style: encoders without a
// runtime consumer yet, reused by the `SimSession` skeleton, #60); the leaf
// folder/item/record helpers stay `pub(crate)`. The batch wrapper
// `build_event_queue_response` lives in `sl-wire` beside its parser.
// ---------------------------------------------------------------------------

/// Builds an LLSD map from `(key, value)` pairs, owning the keys. Keeps the
/// serializers readable versus hand-building a [`HashMap`].
pub(crate) fn llsd_map(entries: Vec<(&str, Llsd)>) -> Llsd {
    Llsd::Map(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Masks a value to its low byte (the `& 0xff` always fits a `u8`).
pub(crate) fn low_byte(value: u32) -> u8 {
    u8::try_from(value & 0xff).unwrap_or(0)
}

/// Masks a 64-bit value to its low byte.
pub(crate) fn low_byte64(value: u64) -> u8 {
    u8::try_from(value & 0xff).unwrap_or(0)
}

/// The four big-endian bytes of a `u32` (the `big_endian_bytes` lint forbids
/// `to_be_bytes`, so the bytes are extracted by hand, mirroring `llsd_u32`).
pub(crate) fn u32_be_bytes(value: u32) -> [u8; 4] {
    [
        low_byte(value >> 24),
        low_byte(value >> 16),
        low_byte(value >> 8),
        low_byte(value),
    ]
}

/// The eight big-endian bytes of a `u64` (mirrors `llsd_u64`).
pub(crate) fn u64_be_bytes(value: u64) -> [u8; 8] {
    [
        low_byte64(value >> 56),
        low_byte64(value >> 48),
        low_byte64(value >> 40),
        low_byte64(value >> 32),
        low_byte64(value >> 24),
        low_byte64(value >> 16),
        low_byte64(value >> 8),
        low_byte64(value),
    ]
}

/// Encodes a `u32` the way `llsd_u32` reads one: a plain integer when it fits in
/// an `i32`, else the 4-byte big-endian binary OpenSim uses for `uint` fields.
pub(crate) fn u32_to_llsd(value: u32) -> Llsd {
    i32::try_from(value).map_or_else(
        |_ignored| Llsd::Binary(u32_be_bytes(value).to_vec()),
        Llsd::Integer,
    )
}

/// Encodes a `u64` the way `llsd_u64` reads one: a plain integer when it fits in
/// an `i32`, else the 8-byte big-endian binary OpenSim uses for `U64` fields.
pub(crate) fn u64_to_llsd(value: u64) -> Llsd {
    i32::try_from(value).map_or_else(
        |_ignored| Llsd::Binary(u64_be_bytes(value).to_vec()),
        Llsd::Integer,
    )
}

/// Encodes a `(x, y, z)` vector as an LLSD `[x, y, z]` real array (the inverse
/// of [`vec3_from_llsd`] / [`llsd_position`]).
pub(crate) fn vec3_to_llsd(vector: (f32, f32, f32)) -> Llsd {
    let (x, y, z) = vector;
    Llsd::Array(vec![
        Llsd::Real(f64::from(x)),
        Llsd::Real(f64::from(y)),
        Llsd::Real(f64::from(z)),
    ])
}

/// Encodes region-local coordinates as an LLSD `[x, y, z]` real array (the
/// inverse of [`region_coords_from_llsd`]).
pub(crate) fn region_coords_to_llsd(coords: RegionCoordinates) -> Llsd {
    vec3_to_llsd((coords.x(), coords.y(), coords.z()))
}

/// Encodes a facing direction as an LLSD `[x, y, z]` real array (the inverse of
/// [`direction_from_llsd`]).
pub(crate) fn direction_to_llsd(direction: Direction) -> Llsd {
    vec3_to_llsd((direction.x(), direction.y(), direction.z()))
}

/// The four IPv4 octets of a socket address (the only address family the wire
/// uses); an IPv6 address degrades to zeroes.
pub(crate) const fn ipv4_octets(addr: SocketAddr) -> [u8; 4] {
    match addr.ip() {
        IpAddr::V4(v4) => v4.octets(),
        IpAddr::V6(_) => [0, 0, 0, 0],
    }
}

/// The side length, in metres, of a standard region — the `RegionSizeX` /
/// `RegionSizeY` a simulator advertises in its event-queue region
/// announcements unless it hosts a var-region.
pub const STANDARD_REGION_SIZE_METRES: u32 = 256;

/// The `LocationID` OpenSim puts in `TeleportFinish` (its
/// `TeleportFinishEvent` hard-codes `4`). Second Life sends
/// [`TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE`]; the viewer ignores the value
/// either way, so the constants document the wire rather than a choice.
pub const TELEPORT_FINISH_LOCATION_ID: u32 = 4;

/// The `LocationID` Second Life puts in `TeleportFinish` (measured on aditi,
/// 2026-10-07, for location and home teleports alike).
pub const TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE: u32 = 3;

/// What a simulator hands the client in a CAPS `TeleportFinish` — the
/// complete record the reference event-queue builders emit
/// (OpenSim `EventQueueGetHandlers.TeleportFinishEvent`): the viewer creates
/// the destination region object from `region_handle` / `region_size`
/// **before** the destination's own handshake arrives, and ignores the event
/// when `agent_id` is not its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TeleportFinishInfo {
    /// The teleporting agent (`AgentID`); the viewer drops an event naming
    /// someone else.
    pub agent_id: AgentKey,
    /// The `LocationID` ([`TELEPORT_FINISH_LOCATION_ID`] on OpenSim,
    /// [`TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE`] on Second Life).
    pub location_id: u32,
    /// The destination simulator's UDP address (`SimIP` + `SimPort`).
    pub dest: SocketAddr,
    /// The destination region's handle (`RegionHandle`).
    pub region_handle: RegionHandle,
    /// The destination region's seed capability URL (`SeedCapability`).
    pub seed: String,
    /// The destination region's maturity byte (`SimAccess`).
    pub sim_access: u8,
    /// The `TeleportFlags` bitfield (how the teleport happened).
    pub teleport_flags: u32,
    /// The destination region's size in metres (`RegionSizeX`, `RegionSizeY`).
    /// OpenSim states it; Second Life sends neither key (`None`).
    pub region_size: Option<(u32, u32)>,
}

/// Serializes a CAPS `TeleportFinish` event body (the element-by-element
/// inverse of the `teleport_finish_from_llsd` parser, whose decoded
/// `CapsTeleportFinish` is a private type — the parser tolerates the
/// handle/size/agent fields being absent, the builder emits what each grid
/// does: the size keys only when a size is given).
#[must_use]
pub fn teleport_finish_to_llsd(info: &TeleportFinishInfo) -> Llsd {
    let region_size = info.region_size;
    let mut fields = vec![
        ("AgentID", Llsd::Uuid(info.agent_id.uuid())),
        ("LocationID", u32_to_llsd(info.location_id)),
        ("SimIP", Llsd::Binary(ipv4_octets(info.dest).to_vec())),
        ("SimPort", Llsd::Integer(i32::from(info.dest.port()))),
        ("RegionHandle", u64_to_llsd(info.region_handle.0)),
        ("SeedCapability", Llsd::String(info.seed.clone())),
        ("SimAccess", Llsd::Integer(i32::from(info.sim_access))),
        ("TeleportFlags", u32_to_llsd(info.teleport_flags)),
    ];
    if let Some((size_x, size_y)) = region_size {
        fields.push(("RegionSizeX", u32_to_llsd(size_x)));
        fields.push(("RegionSizeY", u32_to_llsd(size_y)));
    }
    llsd_map(vec![("Info", Llsd::Array(vec![llsd_map(fields)]))])
}

/// Decodes a CAPS `LandStatReply` event body — the region's top-scripts /
/// top-colliders report as every simulator with an event queue answers a
/// `LandStatRequest` (OpenSim's default, and Second Life; the UDP
/// `LandStatReply` message is marked `UDPDeprecated` for exactly this reason).
///
/// The body is
/// `{ RequestData: [ { ReportType, RequestFlags, TotalObjectCount } ],
///    ReportData: [ { TaskLocalID, TaskID, LocationX/Y/Z, Score, TaskName,
///                    OwnerName } ],
///    DataExtended: [ { MonoScore, OwnerID, ParcelName, PublicURLs, Size,
///                      TimeStamp } ] }`
/// — the two row arrays run in parallel, one `DataExtended` entry per
/// `ReportData` entry, and a report of no rows carries neither array.
///
/// `RequestData` is required (without it there is no report to speak of); every
/// row field defaults, so one malformed row does not drop the report.
pub(crate) fn land_stat_reply_from_caps_llsd(
    body: &Llsd,
) -> Option<(LandStatReportType, u32, u32, Vec<LandStatItem>)> {
    let request = body.get("RequestData").and_then(|data| data.index(0))?;
    let report_type = LandStatReportType::from_u32(u32_member(request, "ReportType"));
    let request_flags = u32_member(request, "RequestFlags");
    let total_object_count = u32_member(request, "TotalObjectCount");
    let rows = body.get("ReportData").and_then(Llsd::as_array);
    let extended = body.get("DataExtended").and_then(Llsd::as_array);
    let items = rows.map_or_else(Vec::new, |rows| {
        rows.iter()
            .enumerate()
            .map(|(index, row)| LandStatItem {
                task_local_id: RegionLocalObjectId(u32_member(row, "TaskLocalID")),
                task_id: ObjectKey::from(uuid_member(row, "TaskID")),
                location: RegionCoordinates::new(
                    f32_member(row, "LocationX"),
                    f32_member(row, "LocationY"),
                    f32_member(row, "LocationZ"),
                ),
                score: LandStatScore::from_wire(report_type, f32_member(row, "Score")),
                task_name: string_member(row, "TaskName"),
                owner_name: string_member(row, "OwnerName").trim().to_owned(),
                extended: extended
                    .and_then(|entries| entries.get(index))
                    .map(land_stat_extended_from_llsd),
            })
            .collect()
    });
    Some((report_type, request_flags, total_object_count, items))
}

/// Decodes a CAPS `DirLandReply` event body: the event-queue form of a land
/// search's results, which is how Second Life answers a `DirLandQuery`.
///
/// The body mirrors the UDP message block for block —
/// `{ AgentData: [ { AgentID } ], QueryData: [ { QueryID } ],
///    QueryReplies: [ { ParcelID, Name, Auction, ForSale, SalePrice,
///                      ActualArea, ProductSKU } ] }`
/// — with the land type's `ProductSKU`, which the UDP template leaves out, on
/// every row. A search that matched nothing carries no `QueryReplies`.
///
/// `QueryData` is required: without the query id nothing can tell which search
/// the rows answer, so `Ok(None)` refuses the body.
///
/// # Errors
///
/// A row whose price or area is negative, as on the UDP path.
pub(crate) fn dir_land_reply_from_caps_llsd(
    body: &Llsd,
) -> Result<Option<(Uuid, Vec<DirLandResult>)>, sl_wire::WireError> {
    let Some(query_id) = body
        .get("QueryData")
        .and_then(|data| data.index(0))
        .and_then(|query| query.get("QueryID"))
        .and_then(Llsd::as_uuid)
    else {
        return Ok(None);
    };
    let rows = body.get("QueryReplies").and_then(Llsd::as_array);
    let results = rows.map_or_else(
        || Ok(Vec::new()),
        |rows| {
            rows.iter()
                .map(|row| {
                    let for_sale = row.get("ForSale").and_then(Llsd::as_bool).unwrap_or(false);
                    Ok(DirLandResult {
                        parcel_id: ParcelKey::from(uuid_member(row, "ParcelID")),
                        name: string_member(row, "Name"),
                        auction: row.get("Auction").and_then(Llsd::as_bool).unwrap_or(false),
                        for_sale,
                        sale_price: crate::types::linden_price_from_wire(
                            for_sale,
                            "SalePrice",
                            i32_member(row, "SalePrice"),
                        )?,
                        actual_area: crate::types::land_area_from_wire(
                            "ActualArea",
                            i32_member(row, "ActualArea"),
                        )?,
                        product_sku: product_sku_member(row),
                    })
                })
                .collect::<Result<Vec<_>, sl_wire::WireError>>()
        },
    )?;
    Ok(Some((query_id, results)))
}

/// The `ProductSKU` of an event-queue land row: the land product's code, or
/// `None` where the row has none or an empty one. Read by the reference's
/// name, as its event-queue dispatch reads it — OpenSim's `ProductSku` (always
/// `0`) is not that field.
fn product_sku_member(row: &Llsd) -> Option<String> {
    row.get("ProductSKU")
        .and_then(Llsd::as_str)
        .map(str::trim)
        .filter(|sku| !sku.is_empty())
        .map(str::to_owned)
}

/// Decodes a `ProductInfoRequest` answer: an array of `{ sku, name,
/// description }` maps, one per land product. `None` refuses a body that is
/// not an array, as the reference does ("Land SKU description response is
/// malformed"); an entry without a SKU names nothing and is dropped.
pub(crate) fn land_products_from_llsd(body: &Llsd) -> Option<Vec<LandProduct>> {
    Some(
        body.as_array()?
            .iter()
            .filter_map(|entry| {
                let sku = string_member(entry, "sku");
                (!sku.is_empty()).then(|| LandProduct {
                    sku,
                    name: string_member(entry, "name"),
                    description: string_member(entry, "description"),
                })
            })
            .collect(),
    )
}

/// The LLSD-XML a simulator answers a `ProductInfoRequest` GET with: the
/// array of `{ sku, name, description }` maps a client reads into
/// [`Event::LandProducts`].
#[must_use]
pub fn land_products_body(products: &[LandProduct]) -> String {
    Llsd::Array(
        products
            .iter()
            .map(|product| {
                Llsd::Map(
                    [
                        ("sku", &product.sku),
                        ("name", &product.name),
                        ("description", &product.description),
                    ]
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), Llsd::String(value.clone())))
                    .collect(),
                )
            })
            .collect(),
    )
    .to_llsd_xml()
}

/// Decodes a CAPS `PlacesReply` event body: the event-queue form of a land
/// holdings lookup, which the template marks `UDPDeprecated`.
///
/// The body mirrors the UDP message block for block —
/// `{ AgentData: [ { AgentID, QueryID } ], TransactionData: [ { TransactionID
/// } ], QueryData: [ { OwnerID, Name, Desc, ActualArea, BillableArea, Flags,
/// GlobalX, GlobalY, GlobalZ, SimName, SnapshotID, Dwell, Price, ProductSKU }
/// ] }` — with the land type's `ProductSKU` the UDP template leaves out.
///
/// `AgentData` is required: it carries the query id, without which nothing can
/// tell which lookup the rows answer, so `Ok(None)` refuses the body.
///
/// # Errors
///
/// A row whose area or price is negative, or whose region name is not one, as
/// on the UDP path.
pub(crate) fn places_reply_from_caps_llsd(
    body: &Llsd,
) -> Result<Option<(Uuid, Uuid, Vec<PlacesResult>)>, sl_wire::WireError> {
    let Some(query_id) = body
        .get("AgentData")
        .and_then(|data| data.index(0))
        .and_then(|agent| agent.get("QueryID"))
        .and_then(Llsd::as_uuid)
    else {
        return Ok(None);
    };
    let transaction_id = body
        .get("TransactionData")
        .and_then(|data| data.index(0))
        .map_or_else(Uuid::nil, |data| uuid_member(data, "TransactionID"));
    let rows = body.get("QueryData").and_then(Llsd::as_array);
    let results = rows.map_or_else(
        || Ok(Vec::new()),
        |rows| {
            rows.iter()
                .map(|row| {
                    Ok(PlacesResult {
                        owner_id: uuid_member(row, "OwnerID"),
                        name: string_member(row, "Name"),
                        description: string_member(row, "Desc"),
                        actual_area: crate::types::land_area_from_wire(
                            "ActualArea",
                            i32_member(row, "ActualArea"),
                        )?,
                        billable_area: crate::types::land_area_from_wire(
                            "BillableArea",
                            i32_member(row, "BillableArea"),
                        )?,
                        flags: u8::try_from(u32_member(row, "Flags")).unwrap_or(u8::MAX),
                        global_position: GlobalCoordinates::new(
                            f64::from(f32_member(row, "GlobalX")),
                            f64::from(f32_member(row, "GlobalY")),
                            f64::from(f32_member(row, "GlobalZ")),
                        ),
                        sim_name: sl_wire::region_name_from_wire(
                            "SimName",
                            string_member(row, "SimName").trim(),
                        )?,
                        snapshot_id: crate::types::optional_key_from_wire(uuid_member(
                            row,
                            "SnapshotID",
                        )),
                        dwell: f32_member(row, "Dwell"),
                        price: crate::types::linden_from_wire("Price", i32_member(row, "Price"))?,
                        product_sku: product_sku_member(row),
                    })
                })
                .collect::<Result<Vec<_>, sl_wire::WireError>>()
        },
    )?;
    Ok(Some((query_id, transaction_id, results)))
}

/// The event-queue `DirLandReply` body answering a land search: the inverse of
/// the client's decoding, and how Second Life answers a `DirLandQuery`
/// (`book/src/gridspec/search.md`).
///
/// `{ AgentData: [ { AgentID } ], QueryData: [ { QueryID } ], QueryReplies: [
/// { ParcelID, Name, Auction, ForSale, SalePrice, ActualArea, ProductSKU } ]
/// }`, the UDP message block for block plus the land type's `ProductSKU` (an
/// empty string for a row without one). No rows leave `QueryReplies` out, as a
/// search that matched nothing does.
///
/// # Errors
///
/// A row whose price or area does not fit its signed 32-bit field.
pub fn dir_land_reply_to_caps_llsd(
    agent_id: Uuid,
    query_id: Uuid,
    results: &[DirLandResult],
) -> Result<Llsd, sl_wire::WireError> {
    let mut entries = vec![
        (
            "AgentData",
            Llsd::Array(vec![llsd_map(vec![("AgentID", Llsd::Uuid(agent_id))])]),
        ),
        (
            "QueryData",
            Llsd::Array(vec![llsd_map(vec![("QueryID", Llsd::Uuid(query_id))])]),
        ),
    ];
    if !results.is_empty() {
        let rows = results
            .iter()
            .map(|row| {
                Ok(llsd_map(vec![
                    ("ParcelID", Llsd::Uuid(row.parcel_id.uuid())),
                    ("Name", Llsd::String(row.name.clone())),
                    ("Auction", Llsd::Boolean(row.auction)),
                    ("ForSale", Llsd::Boolean(row.for_sale)),
                    (
                        "SalePrice",
                        Llsd::Integer(crate::types::linden_price_to_wire(
                            "SalePrice",
                            row.sale_price.as_ref(),
                        )?),
                    ),
                    (
                        "ActualArea",
                        Llsd::Integer(crate::types::land_area_to_wire(
                            "ActualArea",
                            &row.actual_area,
                        )?),
                    ),
                    (
                        "ProductSKU",
                        Llsd::String(row.product_sku.clone().unwrap_or_default()),
                    ),
                ]))
            })
            .collect::<Result<Vec<_>, sl_wire::WireError>>()?;
        entries.push(("QueryReplies", Llsd::Array(rows)));
    }
    Ok(llsd_map(entries))
}

/// The event-queue `PlacesReply` body answering a land holdings lookup: the
/// inverse of the client's decoding, and how Second Life answers a
/// `PlacesQuery` (`book/src/gridspec/search.md`).
///
/// `{ AgentData: [ { AgentID, QueryID } ], TransactionData: [ { TransactionID
/// } ], QueryData: [ { OwnerID, Name, Desc, ActualArea, BillableArea, Flags,
/// GlobalX, GlobalY, GlobalZ, SimName, SnapshotID, Dwell, Price, ProductSKU }
/// ] }`, with the land type's `ProductSKU` (an empty string for a row without
/// one).
///
/// # Errors
///
/// A row whose area or price does not fit its signed 32-bit field.
pub fn places_reply_to_caps_llsd(
    agent_id: Uuid,
    query_id: Uuid,
    transaction_id: Uuid,
    results: &[PlacesResult],
) -> Result<Llsd, sl_wire::WireError> {
    let rows = results
        .iter()
        .map(|row| {
            Ok(llsd_map(vec![
                ("OwnerID", Llsd::Uuid(row.owner_id)),
                ("Name", Llsd::String(row.name.clone())),
                ("Desc", Llsd::String(row.description.clone())),
                (
                    "ActualArea",
                    Llsd::Integer(crate::types::land_area_to_wire(
                        "ActualArea",
                        &row.actual_area,
                    )?),
                ),
                (
                    "BillableArea",
                    Llsd::Integer(crate::types::land_area_to_wire(
                        "BillableArea",
                        &row.billable_area,
                    )?),
                ),
                ("Flags", u32_to_llsd(u32::from(row.flags))),
                ("GlobalX", Llsd::Real(row.global_position.x())),
                ("GlobalY", Llsd::Real(row.global_position.y())),
                ("GlobalZ", Llsd::Real(row.global_position.z())),
                (
                    "SimName",
                    Llsd::String(sl_wire::region_name_to_wire(row.sim_name.as_ref())),
                ),
                (
                    "SnapshotID",
                    Llsd::Uuid(row.snapshot_id.map_or_else(Uuid::nil, |id| id.uuid())),
                ),
                ("Dwell", Llsd::Real(f64::from(row.dwell))),
                (
                    "Price",
                    Llsd::Integer(crate::types::linden_to_wire("Price", &row.price)?),
                ),
                (
                    "ProductSKU",
                    Llsd::String(row.product_sku.clone().unwrap_or_default()),
                ),
            ]))
        })
        .collect::<Result<Vec<_>, sl_wire::WireError>>()?;
    Ok(llsd_map(vec![
        (
            "AgentData",
            Llsd::Array(vec![llsd_map(vec![
                ("AgentID", Llsd::Uuid(agent_id)),
                ("QueryID", Llsd::Uuid(query_id)),
            ])]),
        ),
        (
            "TransactionData",
            Llsd::Array(vec![llsd_map(vec![(
                "TransactionID",
                Llsd::Uuid(transaction_id),
            )])]),
        ),
        ("QueryData", Llsd::Array(rows)),
    ]))
}

/// Decodes one `DataExtended` entry of a CAPS `LandStatReply`.
fn land_stat_extended_from_llsd(entry: &Llsd) -> LandStatExtended {
    LandStatExtended {
        mono_score: f32_member(entry, "MonoScore"),
        // Only a simulator that sends one; a nil id is "not sent" rather than
        // "owned by nobody".
        owner_id: entry
            .get("OwnerID")
            .and_then(Llsd::as_uuid)
            .filter(|id| !id.is_nil())
            .map(AgentKey::from),
        parcel_name: string_member(entry, "ParcelName"),
        public_urls: i32_member(entry, "PublicURLs"),
        script_size_bytes: f32_member(entry, "Size"),
        timestamp: u32_member(entry, "TimeStamp"),
    }
}

/// Decodes a CAPS `ParcelObjectOwnersReply` event body: the event-queue form of
/// a parcel's object-owner tally, one `Data` row per owner and a positional
/// `DataExtended` array beside it.
///
/// A tally of nobody carries no `Data` array at all, and is still a tally — so
/// only a body that is not a map is refused. A nil owner is a simulator's
/// placeholder row and is dropped, as the reference drops it.
pub(crate) fn parcel_object_owners_from_caps_llsd(body: &Llsd) -> Option<Vec<ParcelObjectOwner>> {
    body.as_map()?;
    let extended = body.get("DataExtended").and_then(Llsd::as_array);
    let rows = body.get("Data").and_then(Llsd::as_array);
    Some(rows.map_or_else(Vec::new, |rows| {
        rows.iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let owner_id = uuid_member(row, "OwnerID");
                if owner_id.is_nil() {
                    return None;
                }
                let is_group = row
                    .get("IsGroupOwned")
                    .and_then(Llsd::as_bool)
                    .unwrap_or(false);
                Some(ParcelObjectOwner {
                    owner: crate::types::owner_key_from_wire(owner_id, is_group),
                    count: i32_member(row, "Count"),
                    online_status: row
                        .get("OnlineStatus")
                        .and_then(Llsd::as_bool)
                        .unwrap_or(false),
                    most_recent: extended
                        .and_then(|entries| entries.get(index))
                        .map(|entry| u32_member(entry, "TimeStamp"))
                        .filter(|stamp| *stamp != 0),
                })
            })
            .collect()
    }))
}

/// Serializes a parcel's object-owner tally as a CAPS `ParcelObjectOwnersReply`
/// event body (the inverse of the client's own
/// `parcel_object_owners_from_caps_llsd`).
///
/// Like [`land_stat_reply_to_caps_llsd`], the two arrays are positional, so
/// `DataExtended` is written for every row whenever there are rows, a zero
/// `TimeStamp` standing in for an owner whose most recent rez is not known.
#[must_use]
pub fn parcel_object_owners_to_caps_llsd(owners: &[ParcelObjectOwner]) -> Llsd {
    if owners.is_empty() {
        return llsd_map(Vec::new());
    }
    let rows: Vec<Llsd> = owners
        .iter()
        .map(|owner| {
            llsd_map(vec![
                ("Count", Llsd::Integer(owner.count)),
                ("IsGroupOwned", Llsd::Boolean(owner.owner.is_group())),
                ("OnlineStatus", Llsd::Boolean(owner.online_status)),
                ("OwnerID", Llsd::Uuid(owner.owner.uuid())),
            ])
        })
        .collect();
    let extended: Vec<Llsd> = owners
        .iter()
        .map(|owner| {
            llsd_map(vec![(
                "TimeStamp",
                u32_to_llsd(owner.most_recent.unwrap_or(0)),
            )])
        })
        .collect();
    llsd_map(vec![
        ("Data", Llsd::Array(rows)),
        ("DataExtended", Llsd::Array(extended)),
    ])
}

/// Serializes a top-objects report as a CAPS `LandStatReply` event body (the
/// inverse of the client's own `land_stat_reply_from_caps_llsd`, and the shape
/// OpenSim's `LLClientView::SendLandStatReply` builds).
///
/// The `DataExtended` array is written whenever there are rows, one entry per
/// row, with the defaults of [`LandStatExtended`] standing in for a row that
/// carries none — the two arrays are positional, so a partial one would
/// pair every row after the gap with the wrong extended entry.
#[must_use]
pub fn land_stat_reply_to_caps_llsd(
    report_type: LandStatReportType,
    request_flags: u32,
    total_object_count: u32,
    items: &[LandStatItem],
) -> Llsd {
    let request = llsd_map(vec![
        ("ReportType", u32_to_llsd(report_type.to_u32())),
        ("RequestFlags", u32_to_llsd(request_flags)),
        ("TotalObjectCount", u32_to_llsd(total_object_count)),
    ]);
    let mut entries = vec![("RequestData", Llsd::Array(vec![request]))];
    if !items.is_empty() {
        let rows: Vec<Llsd> = items
            .iter()
            .map(|item| {
                llsd_map(vec![
                    ("LocationX", Llsd::Real(f64::from(item.location.x()))),
                    ("LocationY", Llsd::Real(f64::from(item.location.y()))),
                    ("LocationZ", Llsd::Real(f64::from(item.location.z()))),
                    ("OwnerName", Llsd::String(item.owner_name.clone())),
                    ("Score", Llsd::Real(f64::from(item.score.raw()))),
                    ("TaskID", Llsd::Uuid(item.task_id.uuid())),
                    ("TaskLocalID", u32_to_llsd(item.task_local_id.0)),
                    ("TaskName", Llsd::String(item.task_name.clone())),
                ])
            })
            .collect();
        let extended: Vec<Llsd> = items
            .iter()
            .map(|item| {
                let extended = item.extended.clone().unwrap_or(LandStatExtended {
                    mono_score: 0.0,
                    owner_id: None,
                    parcel_name: String::new(),
                    public_urls: 0,
                    script_size_bytes: 0.0,
                    timestamp: 0,
                });
                llsd_map(vec![
                    ("MonoScore", Llsd::Real(f64::from(extended.mono_score))),
                    (
                        "OwnerID",
                        Llsd::Uuid(
                            extended
                                .owner_id
                                .map_or_else(Uuid::nil, |owner| owner.uuid()),
                        ),
                    ),
                    ("ParcelName", Llsd::String(extended.parcel_name)),
                    ("PublicURLs", Llsd::Integer(extended.public_urls)),
                    ("Size", Llsd::Real(f64::from(extended.script_size_bytes))),
                    ("TimeStamp", u32_to_llsd(extended.timestamp)),
                ])
            })
            .collect();
        entries.push(("ReportData", Llsd::Array(rows)));
        entries.push(("DataExtended", Llsd::Array(extended)));
    }
    llsd_map(entries)
}

/// Serializes a neighbour's region handle, address and size as a CAPS
/// `EnableSimulator` event body (inverse of `enable_simulator_from_caps_llsd`,
/// which reads only the handle and address).
///
/// `region_size`, in metres, is OpenSim's addition (`RegionSizeX` /
/// `RegionSizeY`); Second Life sends neither key (`None`), as it sends neither
/// in a `TeleportFinish`.
#[must_use]
pub fn enable_simulator_to_caps_llsd(
    handle: u64,
    sim: SocketAddr,
    region_size: Option<(u32, u32)>,
) -> Llsd {
    let mut fields = vec![
        ("Handle", u64_to_llsd(handle)),
        ("IP", Llsd::Binary(ipv4_octets(sim).to_vec())),
        ("Port", Llsd::Integer(i32::from(sim.port()))),
    ];
    if let Some((size_x, size_y)) = region_size {
        fields.push(("RegionSizeX", u32_to_llsd(size_x)));
        fields.push(("RegionSizeY", u32_to_llsd(size_y)));
    }
    llsd_map(vec![("SimulatorInfo", Llsd::Array(vec![llsd_map(fields)]))])
}

/// What a simulator hands the client in a CAPS `CrossedRegion` — the avatar
/// walked over a region border, and the client promotes its pre-opened child
/// circuit to the destination without a teleport screen.
///
/// The crossing counterpart of [`TeleportFinishInfo`], and the complete record
/// the reference event-queue builder emits
/// (OpenSim `EventQueueGetHandlers.CrossRegion`): three blocks, because the
/// reference viewer's event-queue translation feeds the body straight into the
/// legacy `CrossedRegion` message and its handler *rejects* the message when
/// `AgentData` does not name the viewer's own agent and session
/// (`process_crossed_region`). A body carrying `RegionData` alone therefore
/// reaches this workspace's client (which reads only that block) and is thrown
/// away by Firestorm.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CrossedRegionInfo {
    /// The crossing agent (`AgentData.AgentID`); the reference viewer drops an
    /// event naming someone else.
    pub agent_id: AgentKey,
    /// The agent's session id (`AgentData.SessionID`), checked the same way.
    pub session_id: Uuid,
    /// The destination region's handle (`RegionData.RegionHandle`).
    pub region_handle: RegionHandle,
    /// The destination simulator's UDP address (`SimIP` + `SimPort`).
    pub dest: SocketAddr,
    /// The destination region's seed capability URL (`SeedCapability`).
    pub seed: String,
    /// Where in the destination region the avatar lands (`Info.Position`).
    pub position: RegionCoordinates,
    /// The `Info.LookAt` field.
    ///
    /// Named for the wire, not for its contents, which differ by grid. Second
    /// Life sends a facing: the unit direction the agent crossed in (`-1 0 0`
    /// for a flight west, measured on aditi 2026-10-07). OpenSim's
    /// `EntityTransferModule` hands the event builder `vel2` — the agent's
    /// horizontal **velocity** when it crosses flying, and zero otherwise (a
    /// walk east at 3.2 m/s sent `0 0 0`). The reference viewer reads neither
    /// field.
    pub look_at: Vector,
    /// The destination region's size in metres (`RegionSizeX`, `RegionSizeY`).
    /// OpenSim states it; Second Life sends neither key (`None`).
    pub region_size: Option<(u32, u32)>,
}

/// Serializes a CAPS `CrossedRegion` event body: the `AgentData`, `Info` and
/// `RegionData` blocks the reference servers send (see [`CrossedRegionInfo`]).
/// The `RegionData` half is the inverse of `crossed_region_from_caps_llsd`,
/// which is all this workspace's client reads.
#[must_use]
pub fn crossed_region_to_caps_llsd(info: &CrossedRegionInfo) -> Llsd {
    let agent = llsd_map(vec![
        ("AgentID", Llsd::Uuid(info.agent_id.uuid())),
        ("SessionID", Llsd::Uuid(info.session_id)),
    ]);
    let placement = llsd_map(vec![
        (
            "LookAt",
            vec3_to_llsd((info.look_at.x, info.look_at.y, info.look_at.z)),
        ),
        ("Position", region_coords_to_llsd(info.position)),
    ]);
    let mut region = vec![
        ("RegionHandle", u64_to_llsd(info.region_handle.0)),
        ("SeedCapability", Llsd::String(info.seed.clone())),
        ("SimIP", Llsd::Binary(ipv4_octets(info.dest).to_vec())),
        ("SimPort", Llsd::Integer(i32::from(info.dest.port()))),
    ];
    if let Some((size_x, size_y)) = info.region_size {
        region.push(("RegionSizeX", u32_to_llsd(size_x)));
        region.push(("RegionSizeY", u32_to_llsd(size_y)));
    }
    llsd_map(vec![
        ("AgentData", Llsd::Array(vec![agent])),
        ("Info", Llsd::Array(vec![placement])),
        ("RegionData", Llsd::Array(vec![llsd_map(region)])),
    ])
}

/// Serializes a child region's address and seed capability as a CAPS
/// `EstablishAgentCommunication` event body (inverse of
/// `establish_agent_communication_from_llsd`, which reads only the address and
/// seed; `agent-id` is what the reference servers send alongside).
#[must_use]
pub fn establish_agent_communication_to_llsd(
    agent_id: AgentKey,
    sim: SocketAddr,
    seed: &str,
) -> Llsd {
    llsd_map(vec![
        ("agent-id", Llsd::Uuid(agent_id.uuid())),
        ("sim-ip-and-port", Llsd::String(sim.to_string())),
        ("seed-capability", Llsd::String(seed.to_owned())),
    ])
}

/// Serializes a CAPS `AgentStateUpdate` event body as Second Life pushes it:
/// the pathfinding `can_modify_navmesh` flag and the `preferences` it names,
/// which are not the stored ones (inverse of `agent_state_update_from_llsd` and
/// `agent_state_preferences_from_llsd`).
#[must_use]
pub fn agent_state_update_to_llsd(
    can_modify_navmesh: bool,
    preferences: &sl_wire::AgentPreferences,
) -> Llsd {
    llsd_map(vec![
        ("can_modify_navmesh", Llsd::Boolean(can_modify_navmesh)),
        (
            "preferences",
            sl_wire::agent_preferences_to_llsd(preferences),
        ),
    ])
}

/// Serializes a [`NavMeshStatus`] as a CAPS `NavMeshStatusUpdate` event body
/// (inverse of `nav_mesh_status_from_llsd`).
#[must_use]
pub fn nav_mesh_status_to_llsd(status: &NavMeshStatus) -> Llsd {
    llsd_map(vec![
        ("region_id", Llsd::Uuid(status.region_id)),
        ("version", u32_to_llsd(status.version)),
        ("status", Llsd::String(status.status.to_wire().to_owned())),
    ])
}

/// Serializes the agent's own id and the dropped group's key as a CAPS
/// `AgentDropGroup` event body (inverse of `agent_drop_group_from_llsd`). The
/// echoed `AgentID` is the agent the simulator removed from `group`.
#[must_use]
pub fn agent_drop_group_to_llsd(agent_id: AgentKey, group: GroupKey) -> Llsd {
    let entry = llsd_map(vec![
        ("AgentID", Llsd::Uuid(agent_id.uuid())),
        ("GroupID", Llsd::Uuid(group.uuid())),
    ]);
    llsd_map(vec![("AgentData", Llsd::Array(vec![entry]))])
}

/// Serializes a [`DisplayNameUpdate`] as a CAPS `DisplayNameUpdate` event body
/// (inverse of `display_name_update_from_llsd`). The top-level `agent_id`
/// echoes the record's own id, matching the reference viewer's
/// `LLAvatarNameCache` push.
#[must_use]
pub fn display_name_update_to_llsd(update: &DisplayNameUpdate) -> Llsd {
    llsd_map(vec![
        ("agent_id", Llsd::Uuid(update.name.id.uuid())),
        (
            "old_display_name",
            Llsd::String(update.old_display_name.clone()),
        ),
        ("agent", update.name.to_llsd()),
    ])
}

/// Serializes a [`SetDisplayNameReply`] as a CAPS `SetDisplayNameReply` event
/// body (inverse of `set_display_name_reply_from_llsd`). The `content` map
/// carries the new name on success or the error tag on failure.
#[must_use]
pub fn set_display_name_reply_to_llsd(reply: &SetDisplayNameReply) -> Llsd {
    let mut content = Vec::new();
    if let Some(name) = &reply.new_display_name {
        content.push(("display_name", Llsd::String(name.clone())));
    }
    if let Some(tag) = &reply.error_tag {
        content.push(("error_tag", Llsd::String(tag.clone())));
    }
    llsd_map(vec![
        ("status", Llsd::Integer(reply.status)),
        ("reason", Llsd::String(reply.reason.clone())),
        ("content", llsd_map(content)),
    ])
}

/// Serializes the windlight-refresh interpolate flag as a CAPS `WindLightRefresh`
/// event body (inverse of `windlight_refresh_from_llsd`).
#[must_use]
pub fn windlight_refresh_to_llsd(interpolate: bool) -> Llsd {
    llsd_map(vec![("Interpolate", Llsd::Integer(i32::from(interpolate)))])
}

/// Serializes a region debug-console command's output as a CAPS
/// `SimConsoleResponse` event body — a bare LLSD string, not a map (inverse of
/// `sim_console_response_from_llsd`).
#[must_use]
pub fn sim_console_response_to_llsd(output: &str) -> Llsd {
    Llsd::String(output.to_owned())
}

/// Serializes a [`RequiredVoiceVersion`] as a CAPS `RequiredVoiceVersion` event
/// body (inverse of `required_voice_version_from_llsd`). `voice_server_type` is
/// omitted when `None`, matching older grids.
#[must_use]
pub fn required_voice_version_to_llsd(version: &RequiredVoiceVersion) -> Llsd {
    let mut entries = vec![
        ("major_version", Llsd::Integer(version.major_version)),
        ("region_name", Llsd::String(version.region_name.clone())),
    ];
    if let Some(server_type) = &version.voice_server_type {
        entries.push(("voice_server_type", Llsd::String(server_type.clone())));
    }
    llsd_map(entries)
}

/// Serializes an [`OpenRegionInfo`] as a CAPS `OpenRegionInfo` event body
/// (inverse of `open_region_info_from_llsd`). Only the `Some` fields are
/// emitted, so an all-`None` value yields an empty map — the simulator sends
/// just the keys it wants to override.
#[must_use]
pub fn open_region_info_to_llsd(info: &OpenRegionInfo) -> Llsd {
    let mut entries: HashMap<String, Llsd> = HashMap::new();
    let mut flag = |key: &str, value: Option<bool>| {
        if let Some(value) = value {
            let _previous = entries.insert(key.to_owned(), Llsd::Integer(i32::from(value)));
        }
    };
    flag("AllowMinimap", info.allow_minimap);
    flag("AllowPhysicalPrims", info.allow_physical_prims);
    flag("ForceDrawDistance", info.force_draw_distance);
    flag("OffsetOfUTCDST", info.offset_of_utc_dst);
    flag("RenderWater", info.render_water);
    flag("ToggleTeenMode", info.teen_mode);
    flag("EnforceMaxBuild", info.enforce_max_build);
    flag("AllowParcelWindLight", info.allow_parcel_windlight);
    let mut real = |key: &str, value: Option<f32>| {
        if let Some(value) = value {
            let _previous = entries.insert(key.to_owned(), Llsd::Real(f64::from(value)));
        }
    };
    real("DrawDistance", info.draw_distance);
    real("TerrainDetailScale", info.terrain_detail_scale);
    real("MaxDragDistance", info.max_drag_distance);
    real("MinHoleSize", info.min_hole_size);
    real("MaxHollowSize", info.max_hollow_size);
    real("MaxPrimScale", info.max_prim_scale);
    real("MaxPhysPrimScale", info.max_phys_prim_scale);
    real("MinPrimScale", info.min_prim_scale);
    real("SayDistance", info.say_distance);
    real("ShoutDistance", info.shout_distance);
    real("WhisperDistance", info.whisper_distance);
    let mut int = |key: &str, value: Option<i32>| {
        if let Some(value) = value {
            let _previous = entries.insert(key.to_owned(), Llsd::Integer(value));
        }
    };
    int(
        "MaxInventoryItemsTransfer",
        info.max_inventory_items_transfer,
    );
    int("MaxLinkCount", info.max_link_count);
    int("MaxLinkCountPhys", info.max_link_count_phys);
    int("OffsetOfUTC", info.offset_of_utc);
    int("ShowTags", info.show_tags);
    int("MaxGroups", info.max_groups);
    let mut position = |prefix: &str, value: Option<RegionCoordinates>| {
        if let Some(value) = value {
            let _x = entries.insert(format!("{prefix}X"), Llsd::Real(f64::from(value.x())));
            let _y = entries.insert(format!("{prefix}Y"), Llsd::Real(f64::from(value.y())));
            let _z = entries.insert(format!("{prefix}Z"), Llsd::Real(f64::from(value.z())));
        }
    };
    position("MaxPos", info.max_position);
    position("MinPos", info.min_position);
    Llsd::Map(entries)
}

/// Serializes an [`Event::ServerAppearanceUpdate`] as an `UpdateAvatarAppearance`
/// capability reply body (inverse of `server_appearance_update_from_llsd`).
#[must_use]
pub fn server_appearance_update_to_llsd(event: &Event) -> Llsd {
    let Event::ServerAppearanceUpdate {
        success,
        error,
        expected_cof_version,
    } = event
    else {
        return Llsd::Undef;
    };
    let mut entries = vec![("success", Llsd::Boolean(*success))];
    if let Some(error) = error {
        entries.push(("error", Llsd::String(error.clone())));
    }
    if let Some(expected) = *expected_cof_version {
        entries.push(("expected", Llsd::Integer(expected)));
    }
    llsd_map(entries)
}

/// Serializes the new Current Outfit Folder version as an `IncrementCOFVersion`
/// capability reply body, `{ version }` (inverse of
/// `cof_version_increment_from_llsd`).
#[must_use]
pub fn cof_version_increment_to_llsd(version: i32) -> Llsd {
    llsd_map(vec![("version", Llsd::Integer(version))])
}

/// Encodes an `f32` as an LLSD real.
fn real(value: f32) -> Llsd {
    Llsd::Real(f64::from(value))
}

/// Encodes an RGB [`Color`] as an LLSD `[r, g, b]` real array.
fn color_to_llsd(color: Color) -> Llsd {
    reals_to_llsd(&[color.red(), color.green(), color.blue()])
}

/// Encodes an RGBA [`ColorAlpha`] as an LLSD `[r, g, b, a]` real array.
fn color_alpha_to_llsd(color: ColorAlpha) -> Llsd {
    reals_to_llsd(&[color.red(), color.green(), color.blue(), color.alpha()])
}

/// Encodes a [`Scale`] as an LLSD `[x, y, z]` real array.
fn scale_to_llsd(scale: Scale) -> Llsd {
    reals_to_llsd(&[scale.x(), scale.y(), scale.z()])
}

/// Encodes a [`Glow`] as an LLSD `[size, reserved, focus]` real array.
fn glow_to_llsd(glow: Glow) -> Llsd {
    reals_to_llsd(&[glow.size(), glow.reserved(), glow.focus()])
}

/// Encodes a [`CloudPosDensity`] as an LLSD `[x, y, density]` real array.
fn cloud_pos_density_to_llsd(value: CloudPosDensity) -> Llsd {
    reals_to_llsd(&[value.position_x(), value.position_y(), value.density()])
}

/// Encodes a slice of `f32` components as an LLSD array of reals (used for the
/// colour / vector / rotation tuples in environment frames).
fn reals_to_llsd(values: &[f32]) -> Llsd {
    Llsd::Array(values.iter().copied().map(real).collect())
}

/// Encodes one of a sky's density profiles as an LLSD array of layer maps (the
/// inverse of `density_profile_from_llsd`).
///
/// `anisotropy` is written only when the layer has one, because the reference
/// writes the key only for a non-zero Mie anisotropy — and its own Rayleigh and
/// absorption validators do not list the key at all.
fn density_profile_to_llsd(layers: &[DensityLayer]) -> Llsd {
    Llsd::Array(
        layers
            .iter()
            .map(|layer| {
                let mut entries = vec![
                    ("width", real(layer.width)),
                    ("exp_term", real(layer.exp_term)),
                    ("exp_scale", real(layer.exp_scale)),
                    ("linear_term", real(layer.linear_term)),
                    ("constant_term", real(layer.constant_term)),
                ];
                if let Some(anisotropy) = layer.anisotropy {
                    entries.push(("anisotropy", real(anisotropy)));
                }
                llsd_map(entries)
            })
            .collect(),
    )
}

/// Encodes [`SkySettings`] into a sky-frame `OSDMap` (the inverse of
/// `sky_settings_from_llsd`). The legacy haze colours/scalars go into a
/// `legacy_haze` sub-map, as the viewer expects.
fn sky_settings_to_llsd(sky: &SkySettings) -> Llsd {
    let legacy_haze = llsd_map(vec![
        ("ambient", color_to_llsd(sky.ambient)),
        ("blue_horizon", color_to_llsd(sky.blue_horizon)),
        ("blue_density", color_to_llsd(sky.blue_density)),
        ("haze_horizon", real(sky.haze_horizon)),
        ("haze_density", real(sky.haze_density)),
        ("density_multiplier", real(sky.density_multiplier)),
        ("distance_multiplier", real(sky.distance_multiplier)),
    ]);
    let mut entries = vec![
        ("type", Llsd::String("sky".to_owned())),
        ("name", Llsd::String(sky.name.clone())),
        (
            "sun_rotation",
            reals_to_llsd(&[
                sky.sun_rotation.x,
                sky.sun_rotation.y,
                sky.sun_rotation.z,
                sky.sun_rotation.s,
            ]),
        ),
        (
            "moon_rotation",
            reals_to_llsd(&[
                sky.moon_rotation.x,
                sky.moon_rotation.y,
                sky.moon_rotation.z,
                sky.moon_rotation.s,
            ]),
        ),
        ("sunlight_color", color_alpha_to_llsd(sky.sunlight_color)),
        ("legacy_haze", legacy_haze),
        ("max_y", real(sky.max_y)),
        ("gamma", real(sky.gamma)),
        ("cloud_color", color_to_llsd(sky.cloud_color)),
        (
            "cloud_pos_density1",
            cloud_pos_density_to_llsd(sky.cloud_pos_density1),
        ),
        (
            "cloud_pos_density2",
            cloud_pos_density_to_llsd(sky.cloud_pos_density2),
        ),
        ("cloud_scale", real(sky.cloud_scale)),
        ("cloud_scroll_rate", reals_to_llsd(&sky.cloud_scroll_rate)),
        ("cloud_shadow", real(sky.cloud_shadow)),
        ("cloud_variance", real(sky.cloud_variance)),
        ("glow", glow_to_llsd(sky.glow)),
        ("star_brightness", real(sky.star_brightness)),
        ("sun_scale", real(sky.sun_scale)),
        ("moon_scale", real(sky.moon_scale)),
        ("moon_brightness", real(sky.moon_brightness)),
        ("sun_arc_radians", real(sky.sun_arc_radians)),
        ("droplet_radius", real(sky.droplet_radius)),
        ("ice_level", real(sky.ice_level)),
        ("moisture_level", real(sky.moisture_level)),
        ("sky_top_radius", real(sky.sky_top_radius)),
        ("sky_bottom_radius", real(sky.sky_bottom_radius)),
        ("planet_radius", real(sky.planet_radius)),
        ("sun_id", optional_texture_to_llsd(sky.sun_texture)),
        ("moon_id", optional_texture_to_llsd(sky.moon_texture)),
        ("cloud_id", optional_texture_to_llsd(sky.cloud_texture)),
        ("bloom_id", optional_texture_to_llsd(sky.bloom_texture)),
        ("halo_id", optional_texture_to_llsd(sky.halo_texture)),
        ("rainbow_id", optional_texture_to_llsd(sky.rainbow_texture)),
        // All three are **required** by the reference's sky validator, with no
        // default to fall back on: a frame missing one fails validation, which
        // empties the day cycle it belongs to ("Must have at least one water and
        // one sky frame!") and leaves the region with no environment at all.
        (
            "rayleigh_config",
            density_profile_to_llsd(&sky.rayleigh_config),
        ),
        ("mie_config", density_profile_to_llsd(&sky.mie_config)),
        (
            "absorption_config",
            density_profile_to_llsd(&sky.absorption_config),
        ),
    ];
    // Only an EEP sky carries `reflection_probe_ambiance`; emitting it for a
    // legacy sky (where it decoded as `0.0`) would flip the reference's
    // `canAutoAdjust` (which keys off the setting's *presence*), so round-trip a
    // legacy sky without it.
    if sky.reflection_probe_ambiance != 0.0 {
        entries.push((
            "reflection_probe_ambiance",
            real(sky.reflection_probe_ambiance),
        ));
    }
    // The two dome values the viewer carries but does not read, and only when
    // the frame had them.
    for (key, value) in [
        ("dome_offset", sky.dome_offset),
        ("dome_radius", sky.dome_radius),
    ] {
        if let Some(value) = value {
            entries.push((key, real(value)));
        }
    }
    llsd_map(entries)
}

/// Encodes [`WaterSettings`] into a water-frame `OSDMap` (the inverse of
/// `water_settings_from_llsd`).
fn water_settings_to_llsd(water: &WaterSettings) -> Llsd {
    llsd_map(vec![
        ("type", Llsd::String("water".to_owned())),
        ("name", Llsd::String(water.name.clone())),
        ("blur_multiplier", real(water.blur_multiplier)),
        ("fresnel_offset", real(water.fresnel_offset)),
        ("fresnel_scale", real(water.fresnel_scale)),
        ("normal_scale", scale_to_llsd(water.normal_scale)),
        ("normal_map", optional_texture_to_llsd(water.normal_map)),
        ("scale_above", real(water.scale_above)),
        ("scale_below", real(water.scale_below)),
        (
            "transparent_texture",
            optional_texture_to_llsd(water.transparent_texture),
        ),
        ("underwater_fog_mod", real(water.underwater_fog_mod)),
        ("water_fog_color", color_to_llsd(water.water_fog_color)),
        ("water_fog_density", real(water.water_fog_density)),
        ("wave1_direction", reals_to_llsd(&water.wave1_direction)),
        ("wave2_direction", reals_to_llsd(&water.wave2_direction)),
    ])
}

/// Encodes one day-cycle track (its keyframes) as an LLSD array of
/// `{key_keyframe, key_name}` maps.
fn track_to_llsd(track: &[DayCycleFrame]) -> Llsd {
    Llsd::Array(
        track
            .iter()
            .map(|frame| {
                llsd_map(vec![
                    ("key_keyframe", real(frame.keyframe)),
                    ("key_name", Llsd::String(frame.name.clone())),
                ])
            })
            .collect(),
    )
}

/// Encodes a [`DayCycle`] into a day-cycle `OSDMap`: its named frames and its
/// tracks (the water track first, then the sky tracks).
fn day_cycle_to_llsd(cycle: &DayCycle) -> Llsd {
    let mut frames: Vec<(&str, Llsd)> = Vec::new();
    for (name, sky) in &cycle.sky_frames {
        frames.push((name.as_str(), sky_settings_to_llsd(sky)));
    }
    for (name, water) in &cycle.water_frames {
        frames.push((name.as_str(), water_settings_to_llsd(water)));
    }
    let mut tracks = vec![track_to_llsd(&cycle.water_track)];
    tracks.extend(cycle.sky_tracks.iter().map(|track| track_to_llsd(track)));
    llsd_map(vec![
        ("type", Llsd::String("daycycle".to_owned())),
        ("name", Llsd::String(cycle.name.clone())),
        ("frames", llsd_map(frames)),
        ("tracks", Llsd::Array(tracks)),
    ])
}

/// Encodes [`EnvironmentSettings`] into the `ExtEnvironment` GET response
/// envelope (the inverse of `environment_from_llsd`): an `environment` map
/// wrapped with `parcel_id` and `success`.
#[must_use]
pub fn environment_to_llsd(env: &EnvironmentSettings) -> Llsd {
    let mut members = vec![
        ("parcel_id", Llsd::Integer(env.parcel_id)),
        ("region_id", Llsd::Uuid(env.region_id)),
        ("day_length", Llsd::Integer(env.day_length)),
        ("day_offset", Llsd::Integer(env.day_offset)),
        ("flags", u32_to_llsd(env.flags)),
        ("env_version", Llsd::Integer(env.env_version)),
        ("track_altitudes", reals_to_llsd(&env.track_altitudes)),
        ("day_cycle", day_cycle_to_llsd(&env.day_cycle)),
    ];
    if let Some(day_asset) = env.day_asset {
        members.push(("day_asset", Llsd::Uuid(day_asset)));
    }
    if let Some(day_names) = day_names_to_llsd(&env.day_names) {
        members.push(("day_names", day_names));
    }
    let environment = llsd_map(members);
    llsd_map(vec![
        ("environment", environment),
        ("parcel_id", Llsd::Integer(env.parcel_id)),
        ("success", Llsd::Boolean(true)),
    ])
}

/// The `ExtEnvironment` reply for a parcel that has no environment of its own:
/// an `environment` saying `is_default` and carrying no day cycle, which is
/// what both grids answer (`environment` conformance case,
/// `book/src/gridspec/environment.md`). A viewer shows such a parcel the
/// region's environment.
pub(crate) fn inheriting_environment_to_llsd(
    parcel_id: i32,
    region_id: Uuid,
    track_altitudes: &[f32; 3],
) -> Llsd {
    llsd_map(vec![
        (
            "environment",
            llsd_map(vec![
                ("is_default", Llsd::Boolean(true)),
                ("parcel_id", Llsd::Integer(parcel_id)),
                ("region_id", Llsd::Uuid(region_id)),
                ("track_altitudes", reals_to_llsd(track_altitudes)),
            ]),
        ),
        ("parcel_id", Llsd::Integer(parcel_id)),
        ("success", Llsd::Boolean(true)),
    ])
}

/// The `ExtEnvironment` URL addressing one scope of one region's environment:
/// the capability's base with `?parcelid=` for a parcel and `&trackno=` for a
/// single sky track.
///
/// Both are **omitted** when they are not being scoped — the reference builds
/// the query only for a parcel or a track (`coroRequestEnvironment`,
/// `coroUpdateEnvironment`, `coroResetEnvironment` all share this shape) — so
/// a whole-region request is the bare capability URL. A grid that defaults a
/// missing `parcelid` to `-1` cannot tell the difference, but one that treats
/// the parameter as a request to look a parcel up can.
#[must_use]
pub fn environment_cap_url(base: &str, parcel_id: Option<i32>, track_no: Option<i32>) -> String {
    match (parcel_id, track_no) {
        (None, None) => base.to_owned(),
        (Some(parcel_id), None) => format!("{base}?parcelid={parcel_id}"),
        (None, Some(track_no)) => format!("{base}?trackno={track_no}"),
        (Some(parcel_id), Some(track_no)) => {
            format!("{base}?parcelid={parcel_id}&trackno={track_no}")
        }
    }
}

/// Builds an `ExtEnvironment` PUT body (the reference viewer's
/// `coroUpdateEnvironment` shape) from an [`EnvironmentUpdate`]: an
/// `environment` envelope carrying each optional field only when `Some`, plus
/// the flags. The inverse is the crate-private `environment_update_from_llsd`
/// (server side).
#[must_use]
pub fn build_environment_update_request(update: &EnvironmentUpdate) -> String {
    let mut entries: Vec<(&str, Llsd)> = Vec::new();
    if let Some(day_length) = update.day_length {
        entries.push(("day_length", Llsd::Integer(day_length)));
    }
    if let Some(day_offset) = update.day_offset {
        entries.push(("day_offset", Llsd::Integer(day_offset)));
    }
    if let Some(track_altitudes) = update.track_altitudes {
        entries.push(("track_altitudes", reals_to_llsd(&track_altitudes)));
    }
    if let Some(day_cycle) = &update.day_cycle {
        entries.push(("day_cycle", day_cycle_to_llsd(day_cycle)));
    }
    if let Some(day_asset) = update.day_asset {
        entries.push(("day_asset", Llsd::Uuid(day_asset)));
    }
    if let Some(day_name) = &update.day_name {
        entries.push(("day_name", Llsd::String(day_name.clone())));
    }
    entries.push(("flags", u32_to_llsd(update.flags)));
    llsd_map(vec![("environment", llsd_map(entries))]).to_llsd_xml()
}

/// Serializes a [`ParcelInfo`] as a CAPS `ParcelProperties` event body (inverse
/// of `parcel_info_from_llsd`). The three trailing single-blocks the parser
/// reads are emitted as one-element arrays, and the CAPS-only `SeeAVs` /
/// `AnyAVSounds` / `GroupAVSounds` booleans only when present.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// the L$ sale price exceeds the signed 32-bit range the wire field can hold.
#[expect(
    clippy::too_many_lines,
    reason = "one entry per ParcelProperties field — a flat inverse of the parser"
)]
pub fn parcel_info_to_llsd(info: &ParcelInfo) -> Result<Llsd, sl_wire::WireError> {
    let mut data = vec![
        ("SequenceID", Llsd::Integer(info.sequence_id)),
        ("RequestResult", Llsd::Integer(info.request_result.to_i32())),
        ("SnapSelection", Llsd::Boolean(info.snap_selection)),
        ("SelfCount", Llsd::Integer(info.self_count)),
        ("OtherCount", Llsd::Integer(info.other_count)),
        ("PublicCount", Llsd::Integer(info.public_count)),
        ("LocalID", Llsd::Integer(info.local_id.0)),
        ("OwnerID", Llsd::Uuid(info.owner.uuid())),
        ("IsGroupOwned", Llsd::Boolean(info.owner.is_group())),
        (
            "GroupID",
            Llsd::Uuid(crate::types::group_to_wire(info.group)),
        ),
        ("AuctionID", u32_to_llsd(info.auction_id)),
        ("ClaimDate", Llsd::Integer(info.claim_date)),
        (
            "ClaimPrice",
            Llsd::Integer(crate::types::linden_to_wire(
                "ClaimPrice",
                &info.claim_price,
            )?),
        ),
        (
            "RentPrice",
            Llsd::Integer(crate::types::linden_to_wire("RentPrice", &info.rent_price)?),
        ),
        ("AABBMin", region_coords_to_llsd(info.aabb_min)),
        ("AABBMax", region_coords_to_llsd(info.aabb_max)),
        (
            "Area",
            Llsd::Integer(crate::types::land_area_to_wire("Area", &info.area)?),
        ),
        ("Bitmap", Llsd::Binary(info.bitmap.clone())),
        ("Status", Llsd::Integer(info.status.to_i32())),
        ("Category", Llsd::Integer(i32::from(info.category.to_u8()))),
        ("MaxPrims", Llsd::Integer(info.max_prims)),
        ("SimWideMaxPrims", Llsd::Integer(info.sim_wide_max_prims)),
        (
            "SimWideTotalPrims",
            Llsd::Integer(info.sim_wide_total_prims),
        ),
        ("TotalPrims", Llsd::Integer(info.total_prims)),
        ("OwnerPrims", Llsd::Integer(info.owner_prims)),
        ("GroupPrims", Llsd::Integer(info.group_prims)),
        ("OtherPrims", Llsd::Integer(info.other_prims)),
        ("SelectedPrims", Llsd::Integer(info.selected_prims)),
        (
            "ParcelPrimBonus",
            Llsd::Real(f64::from(info.parcel_prim_bonus)),
        ),
        ("OtherCleanTime", Llsd::Integer(info.other_clean_time)),
        ("ParcelFlags", u32_to_llsd(info.raw_parcel_flags)),
        (
            "SalePrice",
            Llsd::Integer(crate::types::linden_price_to_wire(
                "SalePrice",
                info.sale_price.as_ref(),
            )?),
        ),
        ("Name", Llsd::String(info.name.clone())),
        ("Desc", Llsd::String(info.description.clone())),
        (
            "MusicURL",
            Llsd::String(sl_wire::optional_url_to_wire(info.music_url.as_ref())),
        ),
        (
            "MediaURL",
            Llsd::String(sl_wire::optional_url_to_wire(info.media_url.as_ref())),
        ),
        (
            "MediaID",
            Llsd::Uuid(crate::types::optional_key_to_wire(info.media_id, |k| {
                k.uuid()
            })),
        ),
        ("MediaAutoScale", Llsd::Boolean(info.media_auto_scale)),
        (
            "AuthBuyerID",
            Llsd::Uuid(crate::types::optional_key_to_wire(
                info.auth_buyer_id,
                |k| k.uuid(),
            )),
        ),
        (
            "SnapshotID",
            Llsd::Uuid(crate::types::optional_key_to_wire(info.snapshot_id, |k| {
                k.uuid()
            })),
        ),
        (
            "PassPrice",
            Llsd::Integer(crate::types::linden_to_wire("PassPrice", &info.pass_price)?),
        ),
        ("PassHours", Llsd::Real(f64::from(info.pass_hours))),
        ("UserLocation", region_coords_to_llsd(info.user_location)),
        ("UserLookAt", direction_to_llsd(info.user_look_at)),
        (
            "LandingType",
            Llsd::Integer(i32::from(info.landing_type.to_u8())),
        ),
        (
            "RegionPushOverride",
            Llsd::Boolean(info.region_push_override),
        ),
        (
            "RegionDenyAnonymous",
            Llsd::Boolean(info.region_deny_anonymous),
        ),
        (
            "RegionDenyIdentified",
            Llsd::Boolean(info.region_deny_identified),
        ),
        (
            "RegionDenyTransacted",
            Llsd::Boolean(info.region_deny_transacted),
        ),
    ];
    data.extend(caps_only_parcel_data(info));
    let age_verification = llsd_map(vec![(
        "RegionDenyAgeUnverified",
        Llsd::Boolean(info.region_deny_age_unverified),
    )]);
    let region_allow_access = llsd_map(vec![(
        "RegionAllowAccessOverride",
        Llsd::Boolean(info.region_allow_access_override),
    )]);
    let parcel_environment = llsd_map(vec![
        (
            "ParcelEnvironmentVersion",
            Llsd::Integer(info.parcel_environment_version),
        ),
        (
            "RegionAllowEnvironmentOverride",
            Llsd::Boolean(info.region_allow_environment_override),
        ),
    ]);
    let mut blocks = vec![
        ("ParcelData", Llsd::Array(vec![llsd_map(data)])),
        ("AgeVerificationBlock", Llsd::Array(vec![age_verification])),
        (
            "RegionAllowAccessBlock",
            Llsd::Array(vec![region_allow_access]),
        ),
        (
            "ParcelEnvironmentBlock",
            Llsd::Array(vec![parcel_environment]),
        ),
    ];
    blocks.extend(caps_only_parcel_blocks(info, ParcelLlsdDialect::OpenSim));
    Ok(llsd_map(blocks))
}

/// Serializes offline IMs as a `ReadOfflineMsgs` capability reply body, as
/// Second Life answers it: an array holding one array of records, and an
/// empty array where nothing is kept (measured on aditi, 2026-10-13 —
/// `book/src/gridspec/chat.md`). The inverse of `offline_messages_from_llsd`.
#[must_use]
pub fn offline_messages_to_llsd(messages: &[InstantMessage]) -> Llsd {
    if messages.is_empty() {
        return Llsd::Array(Vec::new());
    }
    Llsd::Array(vec![Llsd::Array(
        messages.iter().map(offline_message_to_record).collect(),
    )])
}

/// Serializes one [`InstantMessage`] as a `ReadOfflineMsgs` record, in Second
/// Life's shape (measured on aditi, 2026-10-13 and 2026-10-14 —
/// `book/src/gridspec/chat.md`): a nil `transaction-id`, the message's id
/// under `asset_id`, `offline` 1, the time sent again as a date, and the
/// sender's estate as both `parent_estate_id` and `estate_id`. The inverse of
/// [`offline_message_from_record`] up to what that reads back: a friendship
/// offer's or an invitation's id is not read, as the reference does not.
pub(crate) fn offline_message_to_record(im: &InstantMessage) -> Llsd {
    let timestamp = crate::types::optional_u32_to_wire(im.timestamp);
    llsd_map(vec![
        ("from_agent_id", Llsd::Uuid(im.from_agent_id.uuid())),
        ("from_agent_name", Llsd::String(im.from_agent_name.clone())),
        ("to_agent_id", Llsd::Uuid(im.to_agent_id.uuid())),
        ("dialog", Llsd::Integer(i32::from(im.dialog.to_u8()))),
        ("from_group", Llsd::Boolean(im.from_group)),
        (
            "region_id",
            Llsd::Uuid(crate::types::optional_uuid_to_wire(im.region_id)),
        ),
        ("position", region_coords_to_llsd(im.position)),
        ("timestamp", u32_to_llsd(timestamp)),
        (
            "message_time",
            Llsd::String(unix_to_iso8601(i64::from(timestamp)).unwrap_or_default()),
        ),
        ("transaction-id", Llsd::Uuid(Uuid::nil())),
        ("asset_id", Llsd::Uuid(im.id)),
        ("offline", Llsd::Integer(1)),
        ("parent_estate_id", u32_to_llsd(im.parent_estate_id)),
        ("estate_id", u32_to_llsd(im.parent_estate_id)),
        ("message", Llsd::String(im.message.clone())),
        ("binary_bucket", Llsd::Binary(im.binary_bucket.clone())),
    ])
}

/// Serializes an [`Event::ConferenceInvited`] as a `ChatterBoxInvitation` event
/// body (inverse of `chatterbox_invitation_from_llsd`). `session_name` sits at
/// the top level and the bucket nests under `message_params.data`, matching the
/// shape the parser reads. A text invitation carries the `instantmessage`
/// sub-map, a voice one a `voice` sub-map stating the session's
/// `invitation_type` (group, conference or 1:1 call); a voice-only invitation
/// names its session and inviter at the top level, where the reference reads
/// them for a voice call (`llimview.cpp`, `LLViewerChatterBoxInvitation`).
#[must_use]
pub fn chatterbox_invitation_to_llsd(event: &Event) -> Llsd {
    let Event::ConferenceInvited {
        session_id,
        from_agent_id,
        from_name,
        dialog,
        session,
        session_name,
        message,
        channel,
        region_id,
        position,
        parent_estate_id,
        timestamp,
        binary_bucket,
    } = event
    else {
        return Llsd::Undef;
    };
    let from_group = matches!(session, ChatSessionKind::Group { .. });
    // The simulator's multi-agent session type, with the reference's 1:1 call.
    let invitation_type = match session {
        ChatSessionKind::Group { .. } => 0,
        ChatSessionKind::Conference { .. } => 1,
        ChatSessionKind::Direct { .. } => P2P_CHAT_SESSION,
    };
    let voice = || llsd_map(vec![("invitation_type", Llsd::Integer(invitation_type))]);
    let params = llsd_map(vec![
        ("id", Llsd::Uuid(*session_id)),
        ("from_id", Llsd::Uuid(from_agent_id.uuid())),
        ("from_name", Llsd::String(from_name.clone())),
        ("type", Llsd::Integer(i32::from(dialog.to_u8()))),
        ("from_group", Llsd::Boolean(from_group)),
        ("message", Llsd::String(message.clone())),
        ("region_id", Llsd::Uuid(*region_id)),
        ("position", region_coords_to_llsd(*position)),
        ("parent_estate_id", u32_to_llsd(*parent_estate_id)),
        (
            "timestamp",
            u32_to_llsd(crate::types::optional_u32_to_wire(*timestamp)),
        ),
        (
            "data",
            llsd_map(vec![("binary_bucket", Llsd::Binary(binary_bucket.clone()))]),
        ),
    ]);
    let mut body = vec![("session_name", Llsd::String(session_name.clone()))];
    match channel {
        InviteChannel::Text => {
            body.push(("instantmessage", llsd_map(vec![("message_params", params)])));
        }
        InviteChannel::Both => {
            body.push(("instantmessage", llsd_map(vec![("message_params", params)])));
            body.push(("voice", voice()));
        }
        InviteChannel::Voice => {
            body.extend([
                ("session_id", Llsd::Uuid(*session_id)),
                ("from_id", Llsd::Uuid(from_agent_id.uuid())),
                ("from_name", Llsd::String(from_name.clone())),
                ("from_group", Llsd::Boolean(from_group)),
                ("voice", voice()),
            ]);
        }
    }
    llsd_map(body)
}

/// Serializes an [`Event::GroupMemberships`] as the CAPS event-queue
/// `AgentGroupDataUpdate` body (inverse of `group_memberships_from_caps_llsd`).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// a membership's land contribution exceeds the signed 32-bit wire range.
pub fn group_memberships_to_caps_llsd(event: &Event) -> Result<Llsd, sl_wire::WireError> {
    let Event::GroupMemberships(memberships) = event else {
        return Ok(Llsd::Undef);
    };
    let groups = memberships
        .iter()
        .map(|membership| {
            Ok(llsd_map(vec![
                ("GroupID", Llsd::Uuid(membership.group_id.uuid())),
                ("GroupPowers", u64_to_llsd(membership.group_powers)),
                ("AcceptNotices", Llsd::Boolean(membership.accept_notices)),
                (
                    "GroupInsigniaID",
                    Llsd::Uuid(membership.group_insignia_id.uuid()),
                ),
                (
                    "Contribution",
                    Llsd::Integer(crate::types::land_area_to_wire(
                        "Contribution",
                        &membership.contribution,
                    )?),
                ),
                ("GroupName", Llsd::String(membership.group_name.clone())),
            ]))
        })
        .collect::<Result<_, sl_wire::WireError>>()?;
    Ok(llsd_map(vec![("GroupData", Llsd::Array(groups))]))
}

/// Serializes an [`Event::GroupMembers`] as a `GroupMemberData` capability
/// response body (inverse of `group_members_from_caps_llsd`). Each member's
/// title is emitted inline by index into the `titles` array, and `request_id` /
/// `member_count` are dropped (the parser sets them itself: nil and the roster
/// length).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// a member's land contribution exceeds the signed 32-bit wire range.
pub fn group_members_to_caps_llsd(event: &Event) -> Result<Llsd, sl_wire::WireError> {
    let Event::GroupMembers {
        group_id, members, ..
    } = event
    else {
        return Ok(Llsd::Undef);
    };
    let mut titles = Vec::with_capacity(members.len());
    let mut roster = HashMap::with_capacity(members.len());
    for (index, member) in members.iter().enumerate() {
        let title_index = i32::try_from(index).unwrap_or(0);
        titles.push(Llsd::String(member.title.clone()));
        let mut entries = vec![
            (
                "donated_square_meters",
                Llsd::Integer(crate::types::land_area_to_wire(
                    "donated_square_meters",
                    &member.contribution,
                )?),
            ),
            ("last_login", Llsd::String(member.online_status.clone())),
            ("powers", u64_to_llsd(member.agent_powers)),
            ("title", Llsd::Integer(title_index)),
        ];
        if member.is_owner {
            entries.push(("owner", Llsd::Boolean(true)));
        }
        roster.insert(member.agent_id.to_string(), llsd_map(entries));
    }
    Ok(llsd_map(vec![
        ("group_id", Llsd::Uuid(group_id.uuid())),
        ("members", Llsd::Map(roster)),
        ("titles", Llsd::Array(titles)),
        (
            "defaults",
            llsd_map(vec![("default_powers", Llsd::Integer(0))]),
        ),
    ]))
}

/// Serializes `InventoryDescendents` events as a `FetchInventoryDescendents2`
/// capability response body (inverse of `inventory_descendents_from_llsd`):
/// one `folders` entry per event, each carrying its `categories` and `items`.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn inventory_descendents_to_llsd(events: &[Event]) -> Result<Llsd, sl_wire::WireError> {
    let mut folders = Vec::new();
    for event in events {
        let Event::InventoryDescendents {
            folder_id,
            version,
            descendents,
            folders: event_folders,
            items,
        } = event
        else {
            continue;
        };
        let items_llsd = items
            .iter()
            .map(inventory_item_to_llsd)
            .collect::<Result<Vec<_>, _>>()?;
        folders.push(llsd_map(vec![
            ("folder_id", Llsd::Uuid(folder_id.uuid())),
            ("version", Llsd::Integer(*version)),
            ("descendents", Llsd::Integer(*descendents)),
            (
                "categories",
                Llsd::Array(event_folders.iter().map(inventory_folder_to_llsd).collect()),
            ),
            ("items", Llsd::Array(items_llsd)),
        ]));
    }
    Ok(llsd_map(vec![("folders", Llsd::Array(folders))]))
}

/// Serializes a `BulkUpdateInventory` CAPS event-queue body (inverse of
/// `bulk_update_inventory_from_llsd`).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn bulk_update_inventory_to_llsd(
    transaction_id: Uuid,
    folders: &[InventoryFolder],
    items: &[InventoryItem],
) -> Result<Llsd, sl_wire::WireError> {
    let agent = llsd_map(vec![("TransactionID", Llsd::Uuid(transaction_id))]);
    let folder_data = folders
        .iter()
        .map(|folder| {
            llsd_map(vec![
                ("FolderID", Llsd::Uuid(folder.folder_id.uuid())),
                (
                    "ParentID",
                    Llsd::Uuid(crate::types::optional_key_to_wire(folder.parent_id, |p| {
                        p.uuid()
                    })),
                ),
                ("Name", Llsd::String(folder.name.clone())),
                ("Type", Llsd::Integer(i32::from(folder.folder_type))),
            ])
        })
        .collect();
    let item_data = items
        .iter()
        .map(bulk_update_item_to_llsd)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(llsd_map(vec![
        ("AgentData", Llsd::Array(vec![agent])),
        ("FolderData", Llsd::Array(folder_data)),
        ("ItemData", Llsd::Array(item_data)),
    ]))
}

/// The body of an event-queue `RemoveInventoryObjects`: the UDP message's
/// blocks as LLSD arrays of maps, as Second Life sends a template message over
/// the event queue.
pub(crate) fn remove_inventory_objects_to_llsd(
    agent_id: Uuid,
    session_id: Uuid,
    folders: &[InventoryFolderKey],
    items: &[InventoryKey],
) -> Llsd {
    let agent = llsd_map(vec![
        ("AgentID", Llsd::Uuid(agent_id)),
        ("SessionID", Llsd::Uuid(session_id)),
    ]);
    let folder_data = folders
        .iter()
        .map(|folder| llsd_map(vec![("FolderID", Llsd::Uuid(folder.uuid()))]))
        .collect();
    let item_data = items
        .iter()
        .map(|item| llsd_map(vec![("ItemID", Llsd::Uuid(item.uuid()))]))
        .collect();
    llsd_map(vec![
        ("AgentData", Llsd::Array(vec![agent])),
        ("FolderData", Llsd::Array(folder_data)),
        ("ItemData", Llsd::Array(item_data)),
    ])
}

/// Parses an event-queue `RemoveInventoryObjects` body (inverse of
/// [`remove_inventory_objects_to_llsd`]) into the folders and items it names,
/// the same two lists the UDP message carries. Second Life sends it this way
/// when a restore to last position takes a no-copy item away.
///
/// Returns `None` for a body that is not a map, so a malformed event is a
/// decode failure rather than an empty removal. A list that is absent reads as
/// empty, as a block with no entries does on the wire; nil ids are dropped,
/// since they name nothing a model could hold.
pub(crate) fn remove_inventory_objects_from_llsd(
    body: &Llsd,
) -> Option<(Vec<InventoryFolderKey>, Vec<InventoryKey>)> {
    body.as_map()?;
    let ids = |block: &str, field: &str| -> Vec<Uuid> {
        body.get(block)
            .and_then(Llsd::as_array)
            .unwrap_or(&[])
            .iter()
            .map(|entry| uuid_member_lenient(entry, field))
            .filter(|id| !id.is_nil())
            .collect()
    };
    let folders = ids("FolderData", "FolderID")
        .into_iter()
        .map(InventoryFolderKey::from)
        .collect();
    let items = ids("ItemData", "ItemID")
        .into_iter()
        .map(InventoryKey::from)
        .collect();
    Some((folders, items))
}

/// Serializes an [`InventoryItem`] as a flat `BulkUpdateInventory` `ItemData`
/// entry (inverse of [`bulk_update_item_from_llsd`]). `last_owner_id` has no
/// place in this wire form (the parser leaves it nil), so it is not emitted.
///
/// The `U32` fields (the five masks and `Flags`) go out as the big-endian
/// binary a `U32` takes in an LLSD message — what a real simulator sends, so a
/// client fed by this serializer is fed the shape it has to survive.
pub(crate) fn bulk_update_item_to_llsd(item: &InventoryItem) -> Result<Llsd, sl_wire::WireError> {
    let (owner_id, group_id) = crate::types::object_owner_to_wire(item.owner, item.group);
    Ok(llsd_map(vec![
        ("ItemID", Llsd::Uuid(item.item_id.uuid())),
        ("FolderID", Llsd::Uuid(item.folder_id.uuid())),
        ("Name", Llsd::String(item.name.clone())),
        ("Description", Llsd::String(item.description.clone())),
        ("AssetID", Llsd::Uuid(item.asset_id)),
        ("Type", Llsd::Integer(i32::from(item.item_type))),
        ("InvType", Llsd::Integer(i32::from(item.inv_type))),
        ("Flags", llsd_u32_binary(item.flags)),
        ("SaleType", Llsd::Integer(i32::from(item.sale_type))),
        (
            "SalePrice",
            Llsd::Integer(crate::types::linden_price_to_wire(
                "SalePrice",
                item.sale_price.as_ref(),
            )?),
        ),
        ("CreationDate", Llsd::Integer(item.creation_date)),
        ("OwnerID", Llsd::Uuid(owner_id)),
        ("CreatorID", Llsd::Uuid(item.creator_id.uuid())),
        ("GroupID", Llsd::Uuid(group_id)),
        ("GroupOwned", Llsd::Boolean(item.owner.is_group())),
        ("BaseMask", llsd_u32_binary(item.permissions.base.bits())),
        ("OwnerMask", llsd_u32_binary(item.permissions.owner.bits())),
        ("GroupMask", llsd_u32_binary(item.permissions.group.bits())),
        (
            "EveryoneMask",
            llsd_u32_binary(item.permissions.everyone.bits()),
        ),
        (
            "NextOwnerMask",
            llsd_u32_binary(item.permissions.next_owner.bits()),
        ),
    ]))
}

/// Whether an item is a link (`AT_LINK` / `AT_LINK_FOLDER`) rather than an
/// item owning an asset of its own. AIS3 files the two under different
/// `_embedded` keys, so a serializer has to tell them apart.
fn is_link_item(item: &InventoryItem) -> bool {
    let code = i32::from(item.item_type);
    code == crate::types::ASSET_CODE_LINK || code == crate::types::ASSET_CODE_LINK_FOLDER
}

/// Serializes items as an AIS3 uuid-keyed map, the shape every `_embedded`
/// block uses.
fn ais_item_map(items: &[InventoryItem]) -> Result<Llsd, sl_wire::WireError> {
    Ok(Llsd::Map(
        items
            .iter()
            .map(|item| Ok((item.item_id.to_string(), ais_item_to_llsd(item)?)))
            .collect::<Result<_, sl_wire::WireError>>()?,
    ))
}

/// One item as AIS3 states it: the [`inventory_item_to_llsd`] shape, but a
/// link names its target as `linked_id` and carries no `asset_id`, as Second
/// Life's `InventoryAPIv3` does (`book/src/gridspec/appearance.md` §
/// Outfits).
fn ais_item_to_llsd(item: &InventoryItem) -> Result<Llsd, sl_wire::WireError> {
    let mut llsd = inventory_item_to_llsd(item)?;
    // `AT_LINK` and `AT_LINK_FOLDER`.
    let is_link = matches!(item.item_type, 24 | 25);
    if is_link && let Llsd::Map(map) = &mut llsd {
        let _asset = map.remove("asset_id");
        let _previous = map.insert("linked_id".to_owned(), Llsd::Uuid(item.asset_id));
    }
    Ok(llsd)
}

/// Serializes listings as an AIS3 uuid-keyed `categories` map, each entry
/// carrying its own contents when the listing stated them (see
/// [`ais_category_children_reply_to_llsd`]).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an embedded item's L$ sale price exceeds the signed 32-bit range.
fn ais_category_map(folders: &[InventoryListing]) -> Result<Llsd, sl_wire::WireError> {
    Ok(Llsd::Map(
        folders
            .iter()
            .map(|listing| {
                Ok((
                    listing.folder.folder_id.to_string(),
                    ais_listing_to_llsd(listing)?,
                ))
            })
            .collect::<Result<_, sl_wire::WireError>>()?,
    ))
}

/// Serializes folders and items as an AIS3 (`InventoryAPIv3`) response body
/// (inverse of `ais_inventory_update_from_llsd`): the affected objects nest
/// under `_embedded` as uuid-keyed maps.
///
/// **Links go under `_embedded.links`, not `_embedded.items`.** AIS3 files
/// them separately and the reference viewer relies on the distinction twice
/// over: `AISUpdate::parseEmbeddedLinks` gives a link the default permissions
/// a link is supposed to carry, and `AISUpdate::parseDescendentCount` treats a
/// reply as a *complete* listing — the precondition for accepting the folder's
/// `version` — only when it can see all three of `categories`, `links` and
/// `items`. Filing a link under `items` therefore leaves the folder's version
/// permanently unknown, which for the Current Outfit Folder means
/// `LLAppearanceMgr::updateAppearanceFromCOF` never runs and the agent's own
/// avatar stays a cloud. All three keys are emitted even when empty, for the
/// same reason.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn ais_inventory_update_to_llsd(
    folders: &[InventoryListing],
    items: &[InventoryItem],
) -> Result<Llsd, sl_wire::WireError> {
    let (links, plain): (Vec<_>, Vec<_>) = items.iter().cloned().partition(is_link_item);
    Ok(llsd_map(vec![(
        "_embedded",
        llsd_map(vec![
            ("categories", ais_category_map(folders)?),
            ("items", ais_item_map(&plain)?),
            ("links", ais_item_map(&links)?),
        ]),
    )]))
}

/// Serializes an AIS3 `GET /category/<id>/links` (and `/category/current/links`)
/// reply: the folder at the top level with **only** its link items embedded.
///
/// Deliberately not [`ais_category_children_reply_to_llsd`] with the links
/// passed as items: a links fetch is not a complete listing of the folder, so
/// it must not claim to be one. Emitting only `_embedded.links` is what steers
/// `AISUpdate::parseDescendentCount` to its Current-Outfit branch, where a
/// links-only count is the right count; emitting empty `items` and
/// `categories` alongside would instead assert the folder holds nothing else.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn ais_category_links_reply_to_llsd(
    folder: &InventoryFolder,
    links: &[InventoryItem],
) -> Result<Llsd, sl_wire::WireError> {
    let mut reply = inventory_folder_to_llsd(folder);
    if let Llsd::Map(reply_map) = &mut reply {
        let _previous = reply_map.insert(
            "_embedded".to_owned(),
            llsd_map(vec![("links", ais_item_map(links)?)]),
        );
    }
    Ok(reply)
}

/// Serializes an [`InventoryFolder`] as a `CreateInventoryCategory` reply body
/// (inverse of `created_category_from_llsd`; `version` is fixed at 1 by the
/// parser, so it is not emitted).
#[must_use]
pub fn created_category_to_llsd(folder: &InventoryFolder) -> Llsd {
    llsd_map(vec![
        ("folder_id", Llsd::Uuid(folder.folder_id.uuid())),
        (
            "parent_id",
            Llsd::Uuid(crate::types::optional_key_to_wire(folder.parent_id, |p| {
                p.uuid()
            })),
        ),
        ("name", Llsd::String(folder.name.clone())),
        ("type", Llsd::Integer(i32::from(folder.folder_type))),
    ])
}

/// Serializes a `FetchInventory2` / `FetchLib2` per-item fetch reply
/// (`{ agent_id, items: [ … ] }`, each item in the flat `InventoryItemBase`
/// shape `inventory_item_to_llsd` emits) — the server counterpart of
/// `fetch_inventory_items_from_llsd`. The reply never carries an `error`
/// key: the reference viewer treats any `error` member as a failed fetch, so
/// unknown items are simply omitted (OpenSim's tolerance).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn fetch_inventory_items_to_llsd(
    agent_id: Uuid,
    items: &[InventoryItem],
) -> Result<Llsd, sl_wire::WireError> {
    let items_llsd = items
        .iter()
        .map(inventory_item_to_llsd)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(llsd_map(vec![
        ("agent_id", Llsd::Uuid(agent_id)),
        ("items", Llsd::Array(items_llsd)),
    ]))
}

/// Parses a `FetchInventory2` / `FetchLib2` per-item fetch reply
/// (`{ agent_id, items: [ … ] }`) into its items — the client counterpart of
/// [`fetch_inventory_items_to_llsd`]. Nil-id placeholders and non-item
/// entries are skipped, matching the descendents fold.
pub(crate) fn fetch_inventory_items_from_llsd(body: &Llsd) -> Vec<InventoryItem> {
    body.get("items")
        .and_then(Llsd::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(inventory_item_from_llsd)
        .filter(|item| !item.item_id.uuid().is_nil())
        .collect()
}

/// Serializes an AIS3 mutation reply: the [`AisUpdate`](sl_wire::AisUpdate) "meta" change-set
/// (via [`sl_wire::ais_update_to_llsd`]) merged with the affected objects
/// embedded under `_embedded` (the [`ais_inventory_update_to_llsd`] shape).
/// The `_embedded` block is omitted entirely when both slices are empty,
/// matching the grid's meta-only delete replies.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn ais_mutation_reply_to_llsd(
    update: &sl_wire::AisUpdate,
    folders: &[InventoryListing],
    items: &[InventoryItem],
) -> Result<Llsd, sl_wire::WireError> {
    let mut reply = sl_wire::ais_update_to_llsd(update);
    if folders.is_empty() && items.is_empty() {
        return Ok(reply);
    }
    let embedded = ais_inventory_update_to_llsd(folders, items)?;
    if let (Llsd::Map(reply_map), Some(embedded_block)) = (&mut reply, embedded.get("_embedded")) {
        let _previous = reply_map.insert("_embedded".to_owned(), embedded_block.clone());
    }
    Ok(reply)
}

/// Serializes an AIS3 `GET /category/<id>/children` reply: the fetched
/// category's own fields at the top level (the `inventory_folder_to_llsd`
/// shape, which the client's top-level `category_id` probe picks up) plus its
/// contents under `_embedded`, **nested one level per level of the listing**
/// the way the real AIS service nests them.
///
/// Two rules, both of which a viewer's inventory accounting depends on and
/// neither of which a round-trip against our own parser would have caught.
///
/// **A listed folder always carries all three keys** — `categories`, `links`
/// and `items` — even when every one of them is empty. The reference's
/// `AISUpdate::parseDescendentCount` believes a descendent count only from a
/// listing that names all three, and `parseCategory` refuses to record a
/// folder's `version` until it has that count. A folder listed without them is
/// therefore a folder the viewer holds at version and count *unknown* forever,
/// which makes every later update to it fail its accounting.
///
/// **A folder the listing did not open carries no `_embedded` at all**
/// ([`InventoryListing::children`] is `None`). "This folder holds nothing" and
/// "this listing did not go that deep" are different answers, and only the
/// first may be served as an empty listing.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// an item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn ais_category_children_reply_to_llsd(
    listing: &InventoryListing,
) -> Result<Llsd, sl_wire::WireError> {
    ais_listing_to_llsd(listing)
}

/// One folder of a children listing as AIS3 LLSD: its own fields, plus an
/// `_embedded` block of its contents when the listing opened it (see
/// [`ais_category_children_reply_to_llsd`] for why the two cases must differ).
fn ais_listing_to_llsd(listing: &InventoryListing) -> Result<Llsd, sl_wire::WireError> {
    let mut reply = inventory_folder_to_llsd(&listing.folder);
    let Some(children) = listing.children.as_ref() else {
        return Ok(reply);
    };
    let embedded = ais_inventory_update_to_llsd(&children.folders, &children.items)?;
    let embedded = embedded
        .get("_embedded")
        .cloned()
        .unwrap_or_else(|| llsd_map(Vec::new()));
    if let Llsd::Map(reply_map) = &mut reply {
        let _previous = reply_map.insert("_embedded".to_owned(), embedded);
    }
    Ok(reply)
}

/// Serializes an AIS3 `GET /item/<id>` reply: the item at the top level (the
/// `inventory_item_to_llsd` shape), which the client's top-level `item_id`
/// probe in `ais_inventory_update_from_llsd` picks up.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange) if
/// the item's L$ sale price exceeds the signed 32-bit range the wire field can
/// hold.
pub fn ais_item_reply_to_llsd(item: &InventoryItem) -> Result<Llsd, sl_wire::WireError> {
    ais_item_to_llsd(item)
}

/// Serializes an [`InventoryFolder`] as an AIS-shaped `categories` entry (inverse
/// of [`inventory_folder_from_llsd`]).
pub(crate) fn inventory_folder_to_llsd(folder: &InventoryFolder) -> Llsd {
    llsd_map(vec![
        ("category_id", Llsd::Uuid(folder.folder_id.uuid())),
        (
            "parent_id",
            Llsd::Uuid(crate::types::optional_key_to_wire(folder.parent_id, |p| {
                p.uuid()
            })),
        ),
        ("name", Llsd::String(folder.name.clone())),
        ("type_default", Llsd::Integer(i32::from(folder.folder_type))),
        ("version", Llsd::Integer(folder.version)),
    ])
}

/// The AIS3 `PATCH /item/<id>` body that writes `item`'s fields — the
/// reference viewer's `update_inventory_item` on a grid with AIS3, which sends
/// the whole item (`LLInventoryItem::asLLSD`) with its `asset_id` taken out
/// and, for an item whose asset a transaction replaces, the transaction as
/// `hash_id`.
///
/// Unlike the reference's, it leaves the `parent_id` out: AIS3 refuses the
/// whole update where that is not the folder the item is in, and a move goes
/// over UDP, which may overtake an update sent just before it.
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange)
/// if the item's L$ sale price exceeds the signed 32-bit range.
pub fn ais_item_update_body(
    item: &InventoryItem,
    transaction_id: crate::TransactionId,
) -> Result<String, sl_wire::WireError> {
    let mut llsd = inventory_item_to_llsd(item)?;
    if let Llsd::Map(map) = &mut llsd {
        let _asset = map.remove("asset_id");
        let _parent = map.remove("parent_id");
        if !transaction_id.get().is_nil() {
            let _previous = map.insert("hash_id".to_owned(), Llsd::Uuid(transaction_id.get()));
        }
    }
    Ok(llsd.to_llsd_xml())
}

/// The legacy UDP `UpdateInventoryItem` that writes `item`'s fields, as the
/// reference packs it (`LLInventoryItem::packMessage`, with the item's CRC).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange)
/// if the item's L$ sale price exceeds the signed 32-bit range.
pub fn update_inventory_item_message(
    agent_id: AgentKey,
    session_id: Uuid,
    item: &InventoryItem,
    transaction_id: Uuid,
    callback_id: crate::bookkeeping_ids::InventoryCallbackId,
) -> Result<sl_wire::messages::AnyMessage, sl_wire::WireError> {
    use sl_wire::messages::{
        AnyMessage, UpdateInventoryItem, UpdateInventoryItemAgentDataBlock,
        UpdateInventoryItemInventoryDataBlock,
    };
    let (owner_id, group_id) = crate::types::object_owner_to_wire(item.owner, item.group);
    Ok(AnyMessage::UpdateInventoryItem(UpdateInventoryItem {
        agent_data: UpdateInventoryItemAgentDataBlock {
            agent_id: agent_id.uuid(),
            session_id,
            transaction_id,
        },
        inventory_data: vec![UpdateInventoryItemInventoryDataBlock {
            item_id: item.item_id.uuid(),
            folder_id: item.folder_id.uuid(),
            callback_id: callback_id.get(),
            creator_id: item.creator_id.uuid(),
            owner_id,
            group_id,
            base_mask: item.permissions.base.bits(),
            owner_mask: item.permissions.owner.bits(),
            group_mask: item.permissions.group.bits(),
            everyone_mask: item.permissions.everyone.bits(),
            next_owner_mask: item.permissions.next_owner.bits(),
            group_owned: item.owner.is_group(),
            transaction_id,
            r#type: item.item_type,
            inv_type: item.inv_type,
            flags: item.flags,
            sale_type: item.sale_type,
            sale_price: crate::types::linden_price_to_wire("SalePrice", item.sale_price.as_ref())?,
            name: with_nul(&item.name),
            description: with_nul(&item.description),
            creation_date: item.creation_date,
            crc: inventory_item_crc(item, item.folder_id.uuid())?,
        }],
    }))
}

/// Serializes an [`InventoryItem`] as an AIS-shaped `items` entry with the nested
/// `permissions` and `sale_info` maps (inverse of [`inventory_item_from_llsd`]).
pub(crate) fn inventory_item_to_llsd(item: &InventoryItem) -> Result<Llsd, sl_wire::WireError> {
    let (owner_id, group_id) = crate::types::object_owner_to_wire(item.owner, item.group);
    let permissions = llsd_map(vec![
        (
            "base_mask",
            Llsd::Integer(item.permissions.base.bits().cast_signed()),
        ),
        (
            "owner_mask",
            Llsd::Integer(item.permissions.owner.bits().cast_signed()),
        ),
        (
            "group_mask",
            Llsd::Integer(item.permissions.group.bits().cast_signed()),
        ),
        (
            "everyone_mask",
            Llsd::Integer(item.permissions.everyone.bits().cast_signed()),
        ),
        (
            "next_owner_mask",
            Llsd::Integer(item.permissions.next_owner.bits().cast_signed()),
        ),
        ("owner_id", Llsd::Uuid(owner_id)),
        ("last_owner_id", Llsd::Uuid(item.last_owner_id)),
        ("creator_id", Llsd::Uuid(item.creator_id.uuid())),
        ("group_id", Llsd::Uuid(group_id)),
        ("is_owner_group", Llsd::Boolean(item.owner.is_group())),
    ]);
    let sale_info = llsd_map(vec![
        ("sale_type", Llsd::Integer(i32::from(item.sale_type))),
        (
            "sale_price",
            Llsd::Integer(crate::types::linden_price_to_wire(
                "sale_price",
                item.sale_price.as_ref(),
            )?),
        ),
    ]);
    Ok(llsd_map(vec![
        ("item_id", Llsd::Uuid(item.item_id.uuid())),
        ("parent_id", Llsd::Uuid(item.folder_id.uuid())),
        ("name", Llsd::String(item.name.clone())),
        ("desc", Llsd::String(item.description.clone())),
        ("asset_id", Llsd::Uuid(item.asset_id)),
        ("type", Llsd::Integer(i32::from(item.item_type))),
        ("inv_type", Llsd::Integer(i32::from(item.inv_type))),
        ("flags", Llsd::Integer(item.flags.cast_signed())),
        ("created_at", Llsd::Integer(item.creation_date)),
        ("permissions", permissions),
        ("sale_info", sale_info),
    ]))
}

// ---------------------------------------------------------------------------
// Object / scene graph (#16): assembling decoded objects from full-update
// blocks. The packed `ObjectData`/`Data` blob (de)coders live in
// [`crate::object_update`].
// ---------------------------------------------------------------------------

/// A zero [`Vector`], used as the fall-back for absent/short motion fields.
pub(crate) const ZERO_VECTOR: Vector = Vector {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// Packs a unit quaternion into the three-float form a `MultipleObjectUpdate`
/// `Data` blob carries (LL's `LLQuaternion::packToVector3`): normalize, then if
/// the real component is negative negate the vector part so the receiver can
/// reconstruct `w = sqrt(1 - x² - y² - z²) >= 0`.
pub(crate) fn pack_quaternion_to_vec3(rotation: &Rotation) -> [f32; 3] {
    let Rotation { x, y, z, s } = *rotation;
    let magnitude = s.mul_add(s, z.mul_add(z, x.mul_add(x, y * y))).sqrt();
    let (mut x, mut y, mut z) = if magnitude > f32::EPSILON {
        (x / magnitude, y / magnitude, z / magnitude)
    } else {
        (x, y, z)
    };
    if s < 0.0 {
        x = -x;
        y = -y;
        z = -z;
    }
    [x, y, z]
}

/// Unpacks the three-float form a `MultipleObjectUpdate` `Data` blob carries
/// back into a unit quaternion — the inverse of [`pack_quaternion_to_vec3`]
/// (LL's `LLQuaternion::unpackFromVector3`).
///
/// The packing threw the real component away, so it is recovered as
/// `w = sqrt(1 - x² - y² - z²)`, which is why the packer negates a vector part
/// whose real component was negative: the reconstruction can only ever produce
/// the non-negative root, and `q` and `-q` are the same rotation. A blob whose
/// vector part is longer than unit length (rounding, or a client that packed a
/// rotation it had not normalised) would put a negative number under the root,
/// so the radicand is clamped at zero rather than yielding a `NaN` rotation.
pub(crate) fn unpack_quaternion_from_vec3(packed: &Vector) -> Rotation {
    let Vector { x, y, z } = *packed;
    let s = z
        .mul_add(-z, x.mul_add(-x, y.mul_add(-y, 1.0)))
        .max(0.0)
        .sqrt();
    Rotation { x, y, z, s }
}

/// Decodes one `MultipleObjectUpdate` object-data block: the `Type` byte says
/// which of position, rotation and scale the packed `Data` blob carries, in
/// that order, plus the group and uniform modifiers.
///
/// A blob too short for the components its type byte claims is a malformed
/// edit, not a partial one: the fields are positional, so a missing position
/// would silently make the rotation the position. Such a block is rejected
/// whole ([`None`]) rather than half-applied.
pub(crate) fn object_transform_from_wire(type_byte: u8, data: &[u8]) -> Option<ObjectTransform> {
    /// The `Type` bit saying the blob carries a position.
    const HAS_POSITION: u8 = 0x01;
    /// The `Type` bit saying the blob carries a (packed) rotation.
    const HAS_ROTATION: u8 = 0x02;
    /// The `Type` bit saying the blob carries a scale.
    const HAS_SCALE: u8 = 0x04;
    /// The `Type` bit applying the change to the whole linkset.
    const LINK_SET: u8 = 0x08;
    /// The `Type` bit scaling uniformly about the object's centre.
    const UNIFORM: u8 = 0x10;

    let mut reader = sl_wire::Reader::new(data);
    let mut transform = ObjectTransform {
        group: type_byte & LINK_SET != 0,
        uniform: type_byte & UNIFORM != 0,
        ..ObjectTransform::default()
    };
    if type_byte & HAS_POSITION != 0 {
        transform.position = Some(reader.vector3().ok()?);
    }
    if type_byte & HAS_ROTATION != 0 {
        transform.rotation = Some(unpack_quaternion_from_vec3(&reader.vector3().ok()?));
    }
    if type_byte & HAS_SCALE != 0 {
        transform.scale = Some(reader.vector3().ok()?);
    }
    Some(transform)
}

/// Builds an [`Object`] from a full `ObjectUpdate` object-data block.
///
/// # Errors
///
/// Returns [`WireError::InvalidUrl`](sl_wire::WireError::InvalidUrl) when the
/// block carries a non-empty but unparsable media URL.
pub(crate) fn object_from_full_update(
    block: &ObjectUpdateObjectDataBlock,
    region_handle: RegionHandle,
) -> Result<Object, sl_wire::WireError> {
    Ok(Object {
        region_handle,
        local_id: RegionLocalObjectId(block.id),
        // Stamped by the session when the object is cached (`upsert_object`).
        circuit: crate::scoped_id::CircuitId::default(),
        full_id: ObjectKey::from(block.full_id),
        parent_id: RegionLocalObjectId(block.parent_id),
        pcode: block.p_code,
        state: block.state,
        crc: block.crc,
        material: block.material,
        click_action: block.click_action,
        update_flags: block.update_flags,
        scale: block.scale.clone(),
        motion: crate::object_update::full_object_motion(&block.object_data),
        owner_id: block.owner_id,
        sound: block.sound,
        gain: block.gain,
        sound_flags: block.flags,
        sound_radius: block.radius,
        text: trimmed_string(&block.text),
        text_color: block.text_color,
        name_value: trimmed_string(&block.name_value),
        media_url: sl_wire::optional_url_from_wire("MediaURL", &trimmed_string(&block.media_url))?,
        texture_entry: block.texture_entry.clone(),
        texture_anim: block.texture_anim.clone(),
        texture_animation: crate::particles::decode_texture_anim(&block.texture_anim),
        shape: shape_from_full_block(block),
        particle_system: block.ps_block.clone(),
        particles: crate::particles::decode_particle_system(&block.ps_block),
        data: block.data.clone(),
        extra: crate::extra_params::decode_extra_params(&block.extra_params),
        extra_params: block.extra_params.clone(),
        properties: None,
        joint_type: block.joint_type,
        joint_pivot: block.joint_pivot.clone(),
        joint_axis_or_anchor: block.joint_axis_or_anchor.clone(),
    })
}

/// Reads the path/profile [`PrimShapeParams`] from a full `ObjectUpdate` block's
/// individual shape fields. (The compressed update packs the same values as a
/// single 23-byte blob — see `read_compressed_shape` in
/// [`crate::object_update`].)
pub(crate) const fn shape_from_full_block(block: &ObjectUpdateObjectDataBlock) -> PrimShapeParams {
    PrimShapeParams {
        path_curve: block.path_curve,
        profile_curve: block.profile_curve,
        path_begin: block.path_begin,
        path_end: block.path_end,
        path_scale_x: block.path_scale_x,
        path_scale_y: block.path_scale_y,
        path_shear_x: block.path_shear_x,
        path_shear_y: block.path_shear_y,
        path_twist: block.path_twist,
        path_twist_begin: block.path_twist_begin,
        path_radius_offset: block.path_radius_offset,
        path_taper_x: block.path_taper_x,
        path_taper_y: block.path_taper_y,
        path_revolutions: block.path_revolutions,
        path_skew: block.path_skew,
        profile_begin: block.profile_begin,
        profile_end: block.profile_end,
        profile_hollow: block.profile_hollow,
    }
}

/// Reads the path/profile [`PrimShapeParams`] from an `ObjectShape` object-data
/// block (the client→server edit message). The block carries the same quantized
/// path/profile fields as a full `ObjectUpdate` block, so this is the
/// edit-message counterpart of [`shape_from_full_block`].
pub(crate) const fn shape_from_object_shape_block(
    block: &ObjectShapeObjectDataBlock,
) -> PrimShapeParams {
    PrimShapeParams {
        path_curve: block.path_curve,
        profile_curve: block.profile_curve,
        path_begin: block.path_begin,
        path_end: block.path_end,
        path_scale_x: block.path_scale_x,
        path_scale_y: block.path_scale_y,
        path_shear_x: block.path_shear_x,
        path_shear_y: block.path_shear_y,
        path_twist: block.path_twist,
        path_twist_begin: block.path_twist_begin,
        path_radius_offset: block.path_radius_offset,
        path_taper_x: block.path_taper_x,
        path_taper_y: block.path_taper_y,
        path_revolutions: block.path_revolutions,
        path_skew: block.path_skew,
        profile_begin: block.profile_begin,
        profile_end: block.profile_end,
        profile_hollow: block.profile_hollow,
    }
}

/// Builds an [`ObjectProperties`] from an `ObjectProperties` object-data block.
pub(crate) fn object_properties(
    block: &ObjectPropertiesObjectDataBlock,
) -> Result<ObjectProperties, sl_wire::WireError> {
    Ok(ObjectProperties {
        object_id: ObjectKey::from(block.object_id),
        creator_id: AgentKey::from(block.creator_id),
        owner: crate::types::object_owner_from_wire(block.owner_id, block.group_id),
        group: crate::types::group_from_wire(block.group_id),
        last_owner_id: block.last_owner_id,
        creation_date: block.creation_date,
        permissions: Permissions5 {
            base: Permissions::from_bits(block.base_mask),
            owner: Permissions::from_bits(block.owner_mask),
            group: Permissions::from_bits(block.group_mask),
            everyone: Permissions::from_bits(block.everyone_mask),
            next_owner: Permissions::from_bits(block.next_owner_mask),
        },
        ownership_cost: crate::types::linden_from_wire("OwnershipCost", block.ownership_cost)?,
        sale_type: block.sale_type,
        sale_price: crate::types::linden_price_from_wire(
            block.sale_type != 0,
            "SalePrice",
            block.sale_price,
        )?,
        category: block.category,
        inventory_serial: block.inventory_serial,
        item_id: InventoryKey::from(block.item_id),
        folder_id: crate::types::optional_key_from_wire(block.folder_id),
        from_task_id: crate::types::optional_key_from_wire(block.from_task_id),
        aggregate_perms: block.aggregate_perms,
        aggregate_perm_textures: block.aggregate_perm_textures,
        aggregate_perm_textures_owner: block.aggregate_perm_textures_owner,
        name: trimmed_string(&block.name),
        description: trimmed_string(&block.description),
        touch_name: trimmed_string(&block.touch_name),
        sit_name: trimmed_string(&block.sit_name),
        texture_ids: concatenated_uuids(&block.texture_id)
            .into_iter()
            .map(TextureKey::from)
            .collect(),
    })
}

/// Splits a wire blob of back-to-back 16-byte UUIDs into a vector of ids,
/// ignoring any trailing bytes that do not form a complete UUID.
pub(crate) fn concatenated_uuids(bytes: &[u8]) -> Vec<Uuid> {
    bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|chunk| Uuid::from_bytes(*chunk))
        .collect()
}

// ---------------------------------------------------------------------------
// Server-direction encoders for the world-state pushes a simulator sends
// unsolicited (parcel properties, object updates): the inverses of
// `parcel_info`, `parcel_info_from_llsd`, and `object_from_full_update`.
// ---------------------------------------------------------------------------

/// Encodes region-local coordinates as a wire [`Vector`].
const fn region_coords_to_vector(coords: RegionCoordinates) -> Vector {
    Vector {
        x: coords.x(),
        y: coords.y(),
        z: coords.z(),
    }
}

/// Encodes a [`ParcelInfo`] as a UDP `ParcelProperties` message — the exact
/// inverse of [`parcel_info`]. Strings go out NUL-terminated, absent URLs /
/// keys as empty strings / nil UUIDs, and the for-sale price as `0` unless the
/// `FOR_SALE` flag is set (the client reads it back as `None` otherwise).
///
/// # Errors
///
/// Returns [`WireError::ValueOutOfRange`](sl_wire::WireError::ValueOutOfRange)
/// when an L$ amount or the land area exceeds the signed 32-bit wire field.
pub(crate) fn parcel_properties_to_wire(
    info: &ParcelInfo,
) -> Result<ParcelProperties, sl_wire::WireError> {
    use sl_wire::messages::{
        ParcelPropertiesAgeVerificationBlockBlock, ParcelPropertiesParcelDataBlock,
        ParcelPropertiesParcelEnvironmentBlockBlock, ParcelPropertiesRegionAllowAccessBlockBlock,
    };
    let for_sale = info.flags().contains(sl_wire::ParcelFlags::FOR_SALE);
    Ok(ParcelProperties {
        parcel_data: ParcelPropertiesParcelDataBlock {
            request_result: info.request_result.to_i32(),
            sequence_id: info.sequence_id,
            snap_selection: info.snap_selection,
            self_count: info.self_count,
            other_count: info.other_count,
            public_count: info.public_count,
            local_id: info.local_id.0,
            owner_id: info.owner.uuid(),
            is_group_owned: matches!(info.owner, sl_types::key::OwnerKey::Group(_)),
            auction_id: info.auction_id,
            claim_date: info.claim_date,
            claim_price: crate::types::linden_to_wire("ClaimPrice", &info.claim_price)?,
            rent_price: crate::types::linden_to_wire("RentPrice", &info.rent_price)?,
            aabb_min: region_coords_to_vector(info.aabb_min),
            aabb_max: region_coords_to_vector(info.aabb_max),
            bitmap: info.bitmap.clone(),
            area: crate::types::land_area_to_wire("Area", &info.area)?,
            status: u8::try_from(info.status.to_i32()).unwrap_or(u8::MAX),
            sim_wide_max_prims: info.sim_wide_max_prims,
            sim_wide_total_prims: info.sim_wide_total_prims,
            max_prims: info.max_prims,
            total_prims: info.total_prims,
            owner_prims: info.owner_prims,
            group_prims: info.group_prims,
            other_prims: info.other_prims,
            selected_prims: info.selected_prims,
            parcel_prim_bonus: info.parcel_prim_bonus,
            other_clean_time: info.other_clean_time,
            parcel_flags: info.raw_parcel_flags,
            sale_price: crate::types::linden_price_to_wire(
                "SalePrice",
                if for_sale {
                    info.sale_price.as_ref()
                } else {
                    None
                },
            )?,
            name: with_nul(&info.name),
            desc: with_nul(&info.description),
            music_url: with_nul(&sl_wire::optional_url_to_wire(info.music_url.as_ref())),
            media_url: with_nul(&sl_wire::optional_url_to_wire(info.media_url.as_ref())),
            media_id: crate::types::optional_key_to_wire(info.media_id, |k| k.uuid()),
            media_auto_scale: u8::from(info.media_auto_scale),
            group_id: crate::types::group_to_wire(info.group),
            pass_price: crate::types::linden_to_wire("PassPrice", &info.pass_price)?,
            pass_hours: info.pass_hours,
            category: info.category.to_u8(),
            auth_buyer_id: crate::types::optional_key_to_wire(info.auth_buyer_id, |k| k.uuid()),
            snapshot_id: crate::types::optional_key_to_wire(info.snapshot_id, |k| k.uuid()),
            user_location: region_coords_to_vector(info.user_location),
            user_look_at: Vector {
                x: info.user_look_at.x(),
                y: info.user_look_at.y(),
                z: info.user_look_at.z(),
            },
            landing_type: info.landing_type.to_u8(),
            region_push_override: info.region_push_override,
            region_deny_anonymous: info.region_deny_anonymous,
            region_deny_identified: info.region_deny_identified,
            region_deny_transacted: info.region_deny_transacted,
        },
        age_verification_block: ParcelPropertiesAgeVerificationBlockBlock {
            region_deny_age_unverified: info.region_deny_age_unverified,
        },
        region_allow_access_block: ParcelPropertiesRegionAllowAccessBlockBlock {
            region_allow_access_override: info.region_allow_access_override,
        },
        parcel_environment_block: ParcelPropertiesParcelEnvironmentBlockBlock {
            parcel_environment_version: info.parcel_environment_version,
            region_allow_environment_override: info.region_allow_environment_override,
        },
    })
}

/// Encodes a `u32` as the 4-byte big-endian LLSD binary element a `U32` takes
/// in an LLSD message — what the reference's `ll_U32_from_sd` reads and what
/// OpenSim writes for a `uint` field (`ParcelFlags`, `AuctionID`, an inventory
/// item's permission masks); the client's [`llsd_u32`] reads it back.
fn llsd_u32_binary(value: u32) -> Llsd {
    Llsd::Binary(vec![
        low_byte(value >> 24),
        low_byte(value >> 16),
        low_byte(value >> 8),
        low_byte(value),
    ])
}

/// The `ParcelData` fields of a CAPS `ParcelProperties` body the UDP message
/// has no room for — the avatar-visibility booleans — each only when present.
/// Shared by [`parcel_info_to_llsd`] and [`parcel_properties_to_llsd`].
fn caps_only_parcel_data(info: &ParcelInfo) -> Vec<(&'static str, Llsd)> {
    let mut data = Vec::new();
    if let Some(see_avs) = info.see_avs {
        data.push(("SeeAVs", Llsd::Boolean(see_avs)));
    }
    if let Some(any_av_sounds) = info.any_av_sounds {
        data.push(("AnyAVSounds", Llsd::Boolean(any_av_sounds)));
    }
    if let Some(group_av_sounds) = info.group_av_sounds {
        data.push(("GroupAVSounds", Llsd::Boolean(group_av_sounds)));
    }
    data
}

/// The trailing blocks of a CAPS `ParcelProperties` body the UDP message has
/// no room for — `MediaData`, `MediaLinkSharing` and `ParcelExtendedFlags` —
/// each only when present. Shared by [`parcel_info_to_llsd`] and
/// [`parcel_properties_to_llsd`].
fn caps_only_parcel_blocks(
    info: &ParcelInfo,
    dialect: ParcelLlsdDialect,
) -> Vec<(&'static str, Llsd)> {
    let flag = |value: bool| dialect.flag(value);
    let mut blocks = Vec::new();
    if let Some(media) = &info.media_data {
        blocks.push((
            "MediaData",
            Llsd::Array(vec![llsd_map(vec![
                ("MediaDesc", Llsd::String(media.description.clone())),
                ("MediaType", Llsd::String(media.media_type.clone())),
                ("MediaWidth", Llsd::Integer(media.width)),
                ("MediaHeight", Llsd::Integer(media.height)),
                ("MediaLoop", flag(media.looping)),
                ("ObscureMedia", flag(false)),
                ("ObscureMusic", flag(false)),
            ])]),
        ));
    }
    if let Some(sharing) = &info.media_sharing {
        blocks.push((
            "MediaLinkSharing",
            Llsd::Array(vec![llsd_map(vec![
                ("MediaCurrentURL", Llsd::String(sharing.current_url.clone())),
                ("MediaAllowNavigate", Llsd::Boolean(sharing.allow_navigate)),
                (
                    "MediaPreventCameraZoom",
                    Llsd::Boolean(sharing.prevent_camera_zoom),
                ),
                (
                    "MediaURLTimeout",
                    Llsd::Real(f64::from(sharing.url_timeout)),
                ),
            ])]),
        ));
    }
    if let Some(obscure_moap) = info.obscure_moap {
        blocks.push((
            "ParcelExtendedFlags",
            Llsd::Array(vec![llsd_map(vec![(
                "Flags",
                u32_to_llsd(u32::from(obscure_moap)),
            )])]),
        ));
    }
    blocks
}

/// Encodes a [`ParcelInfo`] as a CAPS `ParcelProperties` event body — the
/// inverse of [`parcel_info_from_llsd`]. The `ParcelData` block and the three
/// trailing single-blocks are each a one-element array holding a map, as the
/// event-queue form mirrors the UDP message's block layout. `ParcelFlags` goes
/// out as big-endian binary on both grids; the fields whose wire type differs
/// by grid follow `dialect` ([`ParcelLlsdDialect`]).
#[must_use]
pub(crate) fn parcel_properties_to_llsd(info: &ParcelInfo, dialect: ParcelLlsdDialect) -> Llsd {
    let for_sale = info.flags().contains(sl_wire::ParcelFlags::FOR_SALE);
    let linden = |amount: &sl_types::money::LindenAmount| {
        Llsd::Integer(i32::try_from(amount.0).unwrap_or(i32::MAX))
    };
    let optional_key = |uuid: Uuid| Llsd::Uuid(uuid);
    let mut data = vec![
        ("SequenceID", Llsd::Integer(info.sequence_id)),
        ("RequestResult", Llsd::Integer(info.request_result.to_i32())),
        ("SnapSelection", Llsd::Boolean(info.snap_selection)),
        ("SelfCount", Llsd::Integer(info.self_count)),
        ("OtherCount", Llsd::Integer(info.other_count)),
        ("PublicCount", Llsd::Integer(info.public_count)),
        ("LocalID", Llsd::Integer(info.local_id.0)),
        ("OwnerID", Llsd::Uuid(info.owner.uuid())),
        (
            "IsGroupOwned",
            Llsd::Boolean(matches!(info.owner, sl_types::key::OwnerKey::Group(_))),
        ),
        (
            "AuctionID",
            match dialect {
                ParcelLlsdDialect::SecondLife => llsd_u32_binary(info.auction_id),
                ParcelLlsdDialect::OpenSim => {
                    Llsd::Integer(i32::from_ne_bytes(info.auction_id.to_ne_bytes()))
                }
            },
        ),
        (
            "ClaimDate",
            match dialect {
                ParcelLlsdDialect::SecondLife => Llsd::Integer(info.claim_date),
                ParcelLlsdDialect::OpenSim => unix_to_iso8601(i64::from(info.claim_date))
                    .map_or(Llsd::Integer(info.claim_date), Llsd::Date),
            },
        ),
        ("ClaimPrice", linden(&info.claim_price)),
        ("RentPrice", linden(&info.rent_price)),
        ("AABBMin", region_coords_to_llsd(info.aabb_min)),
        ("AABBMax", region_coords_to_llsd(info.aabb_max)),
        (
            "Area",
            Llsd::Integer(i32::try_from(info.area.0).unwrap_or(i32::MAX)),
        ),
        ("Bitmap", Llsd::Binary(info.bitmap.clone())),
        ("Status", Llsd::Integer(info.status.to_i32())),
        ("Category", Llsd::Integer(i32::from(info.category.to_u8()))),
        ("MaxPrims", Llsd::Integer(info.max_prims)),
        ("SimWideMaxPrims", Llsd::Integer(info.sim_wide_max_prims)),
        (
            "SimWideTotalPrims",
            Llsd::Integer(info.sim_wide_total_prims),
        ),
        ("TotalPrims", Llsd::Integer(info.total_prims)),
        ("OwnerPrims", Llsd::Integer(info.owner_prims)),
        ("GroupPrims", Llsd::Integer(info.group_prims)),
        ("OtherPrims", Llsd::Integer(info.other_prims)),
        ("SelectedPrims", Llsd::Integer(info.selected_prims)),
        (
            "ParcelPrimBonus",
            Llsd::Real(f64::from(info.parcel_prim_bonus)),
        ),
        ("OtherCleanTime", Llsd::Integer(info.other_clean_time)),
        ("ParcelFlags", llsd_u32_binary(info.raw_parcel_flags)),
        (
            "SalePrice",
            match (&info.sale_price, for_sale) {
                (Some(price), true) => linden(price),
                _ => Llsd::Integer(0),
            },
        ),
        ("Name", Llsd::String(info.name.clone())),
        ("Desc", Llsd::String(info.description.clone())),
        (
            "MusicURL",
            Llsd::String(sl_wire::optional_url_to_wire(info.music_url.as_ref())),
        ),
        (
            "MediaURL",
            Llsd::String(sl_wire::optional_url_to_wire(info.media_url.as_ref())),
        ),
        (
            "MediaID",
            optional_key(crate::types::optional_key_to_wire(info.media_id, |k| {
                k.uuid()
            })),
        ),
        ("MediaAutoScale", dialect.flag(info.media_auto_scale)),
        (
            "GroupID",
            Llsd::Uuid(crate::types::group_to_wire(info.group)),
        ),
        ("PassPrice", linden(&info.pass_price)),
        ("PassHours", Llsd::Real(f64::from(info.pass_hours))),
        (
            "AuthBuyerID",
            optional_key(crate::types::optional_key_to_wire(
                info.auth_buyer_id,
                |k| k.uuid(),
            )),
        ),
        (
            "SnapshotID",
            optional_key(crate::types::optional_key_to_wire(info.snapshot_id, |k| {
                k.uuid()
            })),
        ),
        ("UserLocation", region_coords_to_llsd(info.user_location)),
        ("UserLookAt", direction_to_llsd(info.user_look_at)),
        (
            "LandingType",
            Llsd::Integer(i32::from(info.landing_type.to_u8())),
        ),
        (
            "RegionPushOverride",
            Llsd::Boolean(info.region_push_override),
        ),
        (
            "RegionDenyAnonymous",
            Llsd::Boolean(info.region_deny_anonymous),
        ),
        (
            "RegionDenyIdentified",
            Llsd::Boolean(info.region_deny_identified),
        ),
        (
            "RegionDenyTransacted",
            Llsd::Boolean(info.region_deny_transacted),
        ),
    ];
    data.extend(caps_only_parcel_data(info));
    let mut blocks = vec![
        ("ParcelData", Llsd::Array(vec![llsd_map(data)])),
        (
            "AgeVerificationBlock",
            Llsd::Array(vec![llsd_map(vec![(
                "RegionDenyAgeUnverified",
                Llsd::Boolean(info.region_deny_age_unverified),
            )])]),
        ),
        (
            "RegionAllowAccessBlock",
            Llsd::Array(vec![llsd_map(vec![(
                "RegionAllowAccessOverride",
                Llsd::Boolean(info.region_allow_access_override),
            )])]),
        ),
        (
            "ParcelEnvironmentBlock",
            Llsd::Array(vec![llsd_map(vec![
                (
                    "ParcelEnvironmentVersion",
                    Llsd::Integer(info.parcel_environment_version),
                ),
                (
                    "RegionAllowEnvironmentOverride",
                    Llsd::Boolean(info.region_allow_environment_override),
                ),
            ])]),
        ),
    ];
    blocks.extend(caps_only_parcel_blocks(info, dialect));
    llsd_map(blocks)
}

/// Encodes an [`Object`] as a full `ObjectUpdate` object-data block — the
/// inverse of [`object_from_full_update`]. The motion goes through
/// [`encode_object_motion`](crate::object_update::encode_object_motion); the
/// raw `texture_entry` / `texture_anim` / `particle_system` / `extra_params`
/// byte fields are emitted verbatim (they are the wire form the decoder keeps
/// alongside its typed view); strings are NUL-terminated as a simulator sends
/// them. The session-side `circuit` and cached `properties` have no wire form
/// and are dropped.
#[must_use]
pub(crate) fn full_update_block(object: &Object) -> ObjectUpdateObjectDataBlock {
    let shape = &object.shape;
    ObjectUpdateObjectDataBlock {
        id: object.local_id.0,
        state: object.state,
        full_id: object.full_id.uuid(),
        crc: object.crc,
        p_code: object.pcode,
        material: object.material,
        click_action: object.click_action,
        scale: object.scale.clone(),
        object_data: crate::object_update::encode_object_motion(&object.motion),
        parent_id: object.parent_id.0,
        update_flags: object.update_flags,
        path_curve: shape.path_curve,
        profile_curve: shape.profile_curve,
        path_begin: shape.path_begin,
        path_end: shape.path_end,
        path_scale_x: shape.path_scale_x,
        path_scale_y: shape.path_scale_y,
        path_shear_x: shape.path_shear_x,
        path_shear_y: shape.path_shear_y,
        path_twist: shape.path_twist,
        path_twist_begin: shape.path_twist_begin,
        path_radius_offset: shape.path_radius_offset,
        path_taper_x: shape.path_taper_x,
        path_taper_y: shape.path_taper_y,
        path_revolutions: shape.path_revolutions,
        path_skew: shape.path_skew,
        profile_begin: shape.profile_begin,
        profile_end: shape.profile_end,
        profile_hollow: shape.profile_hollow,
        texture_entry: object.texture_entry.clone(),
        texture_anim: object.texture_anim.clone(),
        name_value: if object.name_value.is_empty() {
            Vec::new()
        } else {
            with_nul(&object.name_value)
        },
        data: object.data.clone(),
        text: if object.text.is_empty() {
            Vec::new()
        } else {
            with_nul(&object.text)
        },
        text_color: object.text_color,
        media_url: match &object.media_url {
            Some(url) => with_nul(&sl_wire::url_to_wire(url)),
            None => Vec::new(),
        },
        ps_block: object.particle_system.clone(),
        extra_params: object.extra_params.clone(),
        sound: object.sound,
        owner_id: object.owner_id,
        gain: object.gain,
        flags: object.sound_flags,
        radius: object.sound_radius,
        joint_type: object.joint_type,
        joint_pivot: object.joint_pivot.clone(),
        joint_axis_or_anchor: object.joint_axis_or_anchor.clone(),
    }
}

#[cfg(test)]
mod caps_serializer_tests {
    use std::collections::HashMap;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use super::{ChatSessionKind, InviteChannel};
    use crate::bookkeeping_ids::ImSessionId;

    use crate::types::{AssetType, InventoryListing, InventoryListingChildren, Maturity, MuteType};
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_types::key::AgentKey;
    use sl_types::key::GroupKey;
    use sl_types::key::InventoryFolderKey;
    use sl_types::key::InventoryKey;
    use sl_types::key::ObjectKey;
    use sl_types::key::TextureKey;
    use sl_types::map::GridCoordinates;
    use sl_types::map::RegionCoordinates;
    use sl_types::money::LindenAmount;
    use uuid::Uuid;

    use crate::types::LandArea;
    use sl_wire::Direction;

    use super::{
        CapsTeleportFinish, CrossedRegionInfo, ParcelLlsdDialect, agent_list_updates_from_llsd,
        agent_list_updates_to_llsd, ais_inventory_update_from_llsd, ais_inventory_update_to_llsd,
        ais_updated_category_versions, bulk_update_inventory_from_llsd,
        bulk_update_inventory_to_llsd, chat_session_request_body, chat_session_request_from_llsd,
        chat_session_roster_from_llsd, chat_session_roster_to_llsd,
        chatterbox_invitation_from_llsd, chatterbox_invitation_to_llsd, created_category_from_llsd,
        created_category_to_llsd, crossed_region_from_caps_llsd, crossed_region_to_caps_llsd,
        enable_simulator_from_caps_llsd, enable_simulator_to_caps_llsd,
        establish_agent_communication_from_llsd, establish_agent_communication_to_llsd,
        group_members_from_caps_llsd, group_members_to_caps_llsd, group_memberships_from_caps_llsd,
        group_memberships_to_caps_llsd, inventory_descendents_from_llsd,
        inventory_descendents_to_llsd, offline_messages_from_llsd, offline_messages_to_llsd,
        parcel_info_from_llsd, parcel_info_to_llsd, parcel_properties_to_llsd,
        remove_inventory_objects_from_llsd, remove_inventory_objects_to_llsd,
        server_appearance_update_from_llsd, server_appearance_update_to_llsd,
        session_history_from_llsd, session_history_to_llsd, teleport_finish_from_llsd,
        teleport_finish_to_llsd,
    };
    use super::{ChatSessionAgentUpdate, ServerHistoryMessage, SessionTransition};
    use super::{
        STANDARD_REGION_SIZE_METRES, TELEPORT_FINISH_LOCATION_ID, TeleportFinishInfo,
        inventory_item_from_llsd, ipv4_octets, llsd_map, llsd_port, llsd_u32,
        region_coords_to_llsd, u32_to_llsd, u64_to_llsd, vec3_to_llsd,
    };
    use crate::types::{
        Event, GroupBan, GroupBanAction, GroupMember, GroupMembership, ImDialog, InstantMessage,
        InventoryFolder, InventoryItem, LandingType, ParcelCategory, ParcelInfo,
        ParcelRequestResult, ParcelStatus,
    };
    use sl_types::lsl::Vector;
    use sl_wire::RegionHandle;
    use sl_wire::{Llsd, Permissions, Permissions5};

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A V4 socket address for the given octets and port.
    fn addr(a: u8, b: u8, c: u8, d: u8, port: u16) -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(a, b, c, d)), port)
    }

    /// The strict text-field parsers reject a present-but-malformed value with a
    /// hard `WireError` instead of silently coercing it to nil/`0`, while an
    /// empty optional value is the documented "absent" sentinel (`None`).
    #[test]
    fn strict_field_parsers_reject_malformed_values() {
        let good = "11111111-1111-1111-1111-111111111111";
        // A valid id parses; rendering it back matches the input verbatim.
        assert_eq!(
            super::parse_uuid_field("f", good).map(|id| id.to_string()),
            Ok(good.to_owned())
        );
        assert!(matches!(
            super::parse_uuid_field("f", "not-a-uuid"),
            Err(sl_wire::WireError::InvalidUuid { .. })
        ));
        // Empty optional id is the "absent" sentinel; a present bad one rejects.
        assert_eq!(super::parse_optional_uuid_field("f", "   "), Ok(None));
        assert!(matches!(
            super::parse_optional_uuid_field("f", "bad"),
            Err(sl_wire::WireError::InvalidUuid { .. })
        ));
        assert_eq!(super::parse_u32_field("f", "42"), Ok(42));
        assert!(matches!(
            super::parse_u32_field("f", "-1"),
            Err(sl_wire::WireError::InvalidScalar { .. })
        ));
    }

    /// The `fetch history` reply decoder: a bare oldest-first array of record
    /// maps decodes in order, and the `time` epoch decodes whether the grid
    /// sends it as an LLSD integer or — as Second Life actually does
    /// (`llimview.cpp:835`) — as a real. Non-map entries are skipped, a
    /// zero / negative time is the "absent" sentinel, and field order is
    /// preserved (oldest-first, matching the ring's orientation).
    #[test]
    fn session_history_decodes_int_and_real_time() {
        let body = Llsd::Array(vec![
            super::llsd_map(vec![
                ("from", Llsd::String("First Speaker".to_owned())),
                ("from_id", Llsd::Uuid(Uuid::from_u128(0xA1))),
                ("message", Llsd::String("hello".to_owned())),
                ("num", Llsd::Integer(1)),
                ("time", Llsd::Integer(1_700_000_500)),
            ]),
            super::llsd_map(vec![
                ("from", Llsd::String("Second Speaker".to_owned())),
                ("from_id", Llsd::Uuid(Uuid::from_u128(0xA2))),
                ("message", Llsd::String("world".to_owned())),
                ("num", Llsd::Integer(2)),
                ("time", Llsd::Real(1_700_000_600.0)),
            ]),
            // A non-map element is skipped, not an error.
            Llsd::Integer(7),
            super::llsd_map(vec![
                ("from", Llsd::String("Third Speaker".to_owned())),
                ("from_id", Llsd::Uuid(Uuid::from_u128(0xA3))),
                ("message", Llsd::String("no time".to_owned())),
                ("time", Llsd::Integer(0)),
            ]),
        ]);
        assert_eq!(
            super::session_history_from_llsd(&body),
            vec![
                super::ServerHistoryMessage {
                    sender: AgentKey::from(Uuid::from_u128(0xA1)),
                    sender_name: "First Speaker".to_owned(),
                    text: "hello".to_owned(),
                    timestamp: Some(1_700_000_500),
                },
                super::ServerHistoryMessage {
                    sender: AgentKey::from(Uuid::from_u128(0xA2)),
                    sender_name: "Second Speaker".to_owned(),
                    text: "world".to_owned(),
                    timestamp: Some(1_700_000_600),
                },
                super::ServerHistoryMessage {
                    sender: AgentKey::from(Uuid::from_u128(0xA3)),
                    sender_name: "Third Speaker".to_owned(),
                    text: "no time".to_owned(),
                    timestamp: None,
                },
            ]
        );
    }

    /// A non-array `fetch history` body decodes to an empty backlog (lenient,
    /// like the other CAPS decoders), and the runtime's routing wrapper — the
    /// array under a `history` member beside the stamped session identity — is
    /// accepted transparently.
    #[test]
    fn session_history_accepts_wrapper_and_rejects_non_array() {
        assert_eq!(
            super::session_history_from_llsd(&Llsd::Boolean(true)),
            Vec::new()
        );
        let wrapped = super::llsd_map(vec![
            (
                "history",
                Llsd::Array(vec![super::llsd_map(vec![
                    ("from", Llsd::String("Speaker".to_owned())),
                    ("from_id", Llsd::Uuid(Uuid::from_u128(0xB1))),
                    ("message", Llsd::String("wrapped".to_owned())),
                    ("time", Llsd::Real(1.665_01e9)),
                ])]),
            ),
            ("session-id", Llsd::Uuid(Uuid::from_u128(0xB2))),
            ("from_group", Llsd::Boolean(true)),
        ]);
        // `r1.66501e+09` truncates to whole seconds, as the reference's
        // `.asInteger()` read does.
        assert_eq!(
            super::session_history_from_llsd(&wrapped),
            vec![super::ServerHistoryMessage {
                sender: AgentKey::from(Uuid::from_u128(0xB1)),
                sender_name: "Speaker".to_owned(),
                text: "wrapped".to_owned(),
                timestamp: Some(1_665_010_000),
            }]
        );
    }

    /// A downloaded mute-list file parses line by line: every well-formed entry
    /// is kept in file order, blank lines (including the trailing newline every
    /// such file ends with) are skipped rather than becoming nil mutes, and a
    /// line with no `|flags` suffix — the shape the viewer writes for a
    /// flagless mute — or an empty one — the shape Second Life writes for a
    /// by-name mute — carries no flags. One malformed line fails the **whole**
    /// file: a partially-applied mute list silently un-mutes somebody.
    #[test]
    fn a_mute_list_file_parses_line_by_line() -> Result<(), TestError> {
        let file = concat!(
            "1 11111111-1111-1111-1111-111111111111 Bob Resident|5\n",
            "\n",
            "2 22222222-2222-2222-2222-222222222222 Noisy Object|0\n",
            "0 00000000-0000-0000-0000-000000000000 Someone Else\n",
            // Second Life's by-name entry: an empty flags field.
            "0 00000000-0000-0000-0000-000000000000 Spam Vendor|\n",
        );
        let entries = super::parse_mute_list(file.as_bytes())?;
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.name.as_str(), entry.mute_type, entry.flags.0))
                .collect::<Vec<_>>(),
            vec![
                ("Bob Resident", MuteType::Agent, 5),
                ("Noisy Object", MuteType::Object, 0),
                ("Someone Else", MuteType::ByName, 0),
                ("Spam Vendor", MuteType::ByName, 0),
            ]
        );
        assert_eq!(
            entries.first().map(|entry| entry.id),
            Some(Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111))
        );
        // An empty file is an empty list, not an error.
        assert_eq!(super::parse_mute_list(b"")?, Vec::new());
        // One bad line rejects the file rather than dropping that one mute.
        assert!(matches!(
            super::parse_mute_list(
                b"1 not-a-uuid Bob|5\n2 22222222-2222-2222-2222-222222222222 Obj|0\n"
            ),
            Err(sl_wire::WireError::InvalidUuid { .. })
        ));
        Ok(())
    }

    /// The conference-invitee bucket is the invitees' raw 16-byte ids back to
    /// back, and unpacking it is the exact inverse — including the empty bucket
    /// (a conference with nobody in it). A bucket whose length is not a multiple
    /// of sixteen is a truncated one: the trailing partial id is dropped rather
    /// than padded out into an invitation for the nil agent.
    #[test]
    fn the_invitee_bucket_packs_and_unpacks_raw_ids() {
        let ids = vec![
            Uuid::from_u128(0xA1),
            Uuid::from_u128(0xB2),
            Uuid::from_u128(0xC3),
        ];
        let bucket = super::pack_uuids(&ids);
        assert_eq!(bucket.len(), 48);
        assert_eq!(super::unpack_uuids(&bucket), ids);
        assert_eq!(super::pack_uuids(&[]), Vec::<u8>::new());
        assert_eq!(super::unpack_uuids(&[]), Vec::<Uuid>::new());
        // A trailing partial chunk is ignored, not zero-extended.
        let mut truncated = bucket.clone();
        truncated.truncate(bucket.len().saturating_sub(5));
        assert_eq!(
            super::unpack_uuids(&truncated),
            ids.get(..2).unwrap_or_default()
        );
    }

    /// The give-inventory bucket is the offered asset's type byte followed by
    /// its raw 16 id bytes. A type whose code does not fit that byte — the
    /// "no asset" sentinel `-1`, and any code above 255 — is a hard error rather
    /// than a silently-written `0`, which would tag the offer as a *texture* and
    /// hand the recipient the wrong kind of thing.
    #[test]
    fn an_inventory_offer_bucket_is_a_type_byte_and_an_id() -> Result<(), TestError> {
        let id = Uuid::from_u128(0x1234_5678_9ABC_DEF0_1234_5678_9ABC_DEF0);
        let bucket = super::inventory_offer_bucket(AssetType::Landmark, id)?;
        assert_eq!(bucket.len(), 17);
        assert_eq!(bucket.first().copied(), Some(3));
        assert_eq!(bucket.get(1..), Some(id.as_bytes().as_slice()));
        for code in [-1_i32, 300] {
            assert!(matches!(
                super::inventory_offer_bucket(AssetType::Other(code), id),
                Err(sl_wire::WireError::ValueOutOfRange {
                    field,
                    value,
                }) if field == "inventory_offer_asset_type" && value == i64::from(code)
            ));
        }
        Ok(())
    }

    /// The 1:1 IM session id is the byte-wise XOR of the two agent ids, so both
    /// sides of a conversation compute the **same** id without either being
    /// told it — which is what makes an incoming IM land in the window the
    /// outgoing one opened. An IM to oneself is the exception: the XOR would be
    /// nil (the "no session" sentinel), so the agent's own id stands in.
    #[test]
    fn the_im_session_id_is_the_xor_of_the_two_agents() {
        let alice = AgentKey::from(Uuid::from_u128(0x0F0F_0F0F_0000_0000_0000_0000_0000_00A1));
        let bob = AgentKey::from(Uuid::from_u128(0x00FF_00FF_0000_0000_0000_0000_0000_00B2));
        let session = super::compute_im_session_id(alice, bob);
        // Symmetric: neither side is privileged.
        assert_eq!(session, super::compute_im_session_id(bob, alice));
        assert_eq!(
            session,
            Uuid::from_u128(0x0FF0_0FF0_0000_0000_0000_0000_0000_0013)
        );
        // XOR-ing the session id back with one id yields the other.
        assert_eq!(
            super::compute_im_session_id(alice, AgentKey::from(session)),
            bob.uuid()
        );
        // An IM to oneself keeps the agent's own id rather than going nil.
        assert_eq!(super::compute_im_session_id(alice, alice), alice.uuid());
        assert_ne!(super::compute_im_session_id(alice, alice), Uuid::nil());
    }

    /// The `RegionHandshake` encoder and decoder are inverses: everything the
    /// message carries survives a client-side decode and a server-side re-encode
    /// unchanged — the region name and its 64-bit extended flags, the maturity
    /// and product classification, and the terrain compositing parameters the
    /// ground shader needs. The handle and grid coordinates are *not* wire
    /// fields (the client knows them from the circuit), so they come from the
    /// caller on both passes.
    #[test]
    fn a_region_handshake_round_trips_through_its_identity() -> Result<(), TestError> {
        use sl_wire::messages::{
            RegionHandshake, RegionHandshakeRegionInfo2Block, RegionHandshakeRegionInfo3Block,
            RegionHandshakeRegionInfo4Block, RegionHandshakeRegionInfoBlock,
        };

        let handle = RegionHandle::from_grid(1000, 1001);
        let texture = Uuid::from_u128;
        let handshake = RegionHandshake {
            region_info: RegionHandshakeRegionInfoBlock {
                region_flags: 0x0000_8001,
                sim_access: sl_wire::sim_access::MATURE,
                sim_name: super::with_nul("Test Region"),
                sim_owner: Uuid::from_u128(0x0E11),
                is_estate_manager: true,
                water_height: 20.0,
                billable_factor: 1.0,
                cache_id: Uuid::from_u128(0xCAC4E),
                terrain_base0: Uuid::nil(),
                terrain_base1: Uuid::nil(),
                terrain_base2: Uuid::nil(),
                terrain_base3: Uuid::nil(),
                terrain_detail0: texture(0xD0),
                terrain_detail1: texture(0xD1),
                terrain_detail2: texture(0xD2),
                terrain_detail3: texture(0xD3),
                terrain_start_height00: 10.0,
                terrain_start_height01: 11.0,
                terrain_start_height10: 12.0,
                terrain_start_height11: 13.0,
                terrain_height_range00: 60.0,
                terrain_height_range01: 61.0,
                terrain_height_range10: 62.0,
                terrain_height_range11: 63.0,
            },
            region_info2: RegionHandshakeRegionInfo2Block {
                region_id: Uuid::from_u128(0x8E61_0000),
            },
            region_info3: RegionHandshakeRegionInfo3Block {
                cpu_class_id: 1200,
                cpu_ratio: 4,
                colo_name: Vec::new(),
                product_sku: super::with_nul("023"),
                product_name: super::with_nul("Estate / Full Region"),
            },
            region_info4: vec![RegionHandshakeRegionInfo4Block {
                region_flags_extended: 0x0000_0001_0000_8001,
                region_protocols: 0x0000_0000_0000_0003,
            }],
        };

        let identity = super::region_identity(&handshake, handle)?;
        assert_eq!(
            identity.sim_name.as_ref().map(AsRef::as_ref),
            Some("Test Region")
        );
        assert_eq!(identity.region_handle, handle);
        assert_eq!(identity.grid_coordinates, GridCoordinates::from(handle));
        assert_eq!(identity.maturity, Maturity::Mature);
        assert_eq!(
            identity.region_flags_extended,
            Some(sl_wire::RegionFlags::from_bits(0x0000_0001_0000_8001))
        );
        assert_eq!(
            identity.terrain.detail_textures,
            [texture(0xD0), texture(0xD1), texture(0xD2), texture(0xD3)]
        );

        // Re-encoding and decoding again reproduces the same identity, so the
        // simulator side can answer with exactly what it was told.
        let reencoded = super::region_handshake_message(&identity);
        assert_eq!(super::region_identity(&reencoded, handle)?, identity);
        // The name survives the NUL-padded wire field verbatim.
        assert_eq!(
            super::trimmed_string(&reencoded.region_info.sim_name),
            "Test Region"
        );
        Ok(())
    }

    /// A mute-list line with an unparsable UUID or flags is a hard error rather
    /// than a silent nil-mute / zero-flags; a blank line is skipped (`Ok(None)`).
    #[test]
    fn parse_mute_line_rejects_malformed_lines() {
        // A well-formed line yields an entry with the parsed name and flags.
        assert!(matches!(
            super::parse_mute_line("1 11111111-1111-1111-1111-111111111111 Bob|5"),
            Ok(Some(ref entry)) if entry.name == "Bob" && entry.flags.0 == 5
        ));
        assert_eq!(super::parse_mute_line("   "), Ok(None));
        assert!(matches!(
            super::parse_mute_line("1 not-a-uuid Bob|5"),
            Err(sl_wire::WireError::InvalidUuid { .. })
        ));
        assert!(matches!(
            super::parse_mute_line("1 11111111-1111-1111-1111-111111111111 Bob|notflags"),
            Err(sl_wire::WireError::InvalidScalar { .. })
        ));
    }

    /// A task-inventory `Xfer` listing in OpenSim's exact tab-delimited text
    /// format parses into its items: the leading `inv_object` folder header is
    /// skipped, permission masks and ids resolve, `name`/`desc` terminators are
    /// stripped, and a nil `asset_id` (the redacted case) becomes `None`.
    #[test]
    fn parse_task_inventory_reads_items() -> Result<(), sl_wire::WireError> {
        let prim = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
        let item = Uuid::from_u128(0x3333_3333_3333_3333_3333_3333_3333_3333);
        let creator = Uuid::from_u128(0x4444_4444_4444_4444_4444_4444_4444_4444);
        let asset = Uuid::from_u128(0x5555_5555_5555_5555_5555_5555_5555_5555);
        // Assembled exactly as `SceneObjectPartInventory.RequestInventoryFile`
        // writes it: a `Contents` folder header, then a script item, then a
        // second item whose asset id is redacted to nil.
        let listing = format!(
            "\tinv_object\t0\n\t{{\n\
             \t\tobj_id\t00000000-0000-0000-0000-000000000000\n\
             \t\tparent_id\t{prim}\n\
             \t\ttype\tcategory\n\
             \t\tname\tContents|\n\t}}\n\
             \tinv_item\t0\n\t{{\n\
             \t\titem_id\t{item}\n\
             \t\tparent_id\t{prim}\n\
             \t\tpermissions 0\n\t\t{{\n\
             \t\t\tbase_mask\t7fffffff\n\
             \t\t\towner_mask\t7fffffff\n\
             \t\t\tgroup_mask\t00000000\n\
             \t\t\teveryone_mask\t00000000\n\
             \t\t\tnext_owner_mask\t0008e000\n\
             \t\t\tcreator_id\t{creator}\n\
             \t\t\tlast_owner_id\t{creator}\n\
             \t\t\tgroup_id\t00000000-0000-0000-0000-000000000000\n\
             \t\t\towner_id\t{creator}\n\
             \t\t\tgroup_owned\t0\n\t\t}}\n\
             \t\tasset_id\t{asset}\n\
             \t\ttype\tlsltext\n\
             \t\tinv_type\tscript\n\
             \t\tflags\t00000000\n\
             \t\tsale_info\t0\n\t\t{{\n\
             \t\t\tsale_type\tnot\n\
             \t\t\tsale_price\t0\n\t\t}}\n\
             \t\tname\tHello World Script|\n\
             \t\tdesc\t|\n\
             \t\tcreation_date\t1700000000\n\t}}\n\
             \tinv_item\t0\n\t{{\n\
             \t\titem_id\t{item}\n\
             \t\tparent_id\t{prim}\n\
             \t\tpermissions 0\n\t\t{{\n\
             \t\t\tbase_mask\t0007ffff\n\
             \t\t\towner_mask\t0007ffff\n\
             \t\t\tgroup_mask\t00000000\n\
             \t\t\teveryone_mask\t00000000\n\
             \t\t\tnext_owner_mask\t0007ffff\n\
             \t\t\tcreator_id\t{creator}\n\
             \t\t\tlast_owner_id\t{creator}\n\
             \t\t\tgroup_id\t00000000-0000-0000-0000-000000000000\n\
             \t\t\towner_id\t{creator}\n\
             \t\t\tgroup_owned\t0\n\t\t}}\n\
             \t\tasset_id\t00000000-0000-0000-0000-000000000000\n\
             \t\ttype\tnotecard\n\
             \t\tinv_type\tnotecard\n\
             \t\tflags\t00000000\n\
             \t\tsale_info\t0\n\t\t{{\n\
             \t\t\tsale_type\tnot\n\
             \t\t\tsale_price\t0\n\t\t}}\n\
             \t\tname\tReadme|\n\
             \t\tdesc\ta note|\n\
             \t\tcreation_date\t1700000001\n\t}}\n",
        );
        let items = super::parse_task_inventory(listing.as_bytes())?;
        // Slice-match instead of indexing (denied by the restriction lints).
        let [script, note] = items.as_slice() else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "item_count".into(),
                value: items.len().to_string(),
            });
        };

        assert_eq!(script.item_id, InventoryKey::from(item));
        assert_eq!(script.parent_task, ObjectKey::from(prim));
        assert_eq!(script.permissions.base, Permissions::from_bits(0x7fff_ffff));
        assert_eq!(
            script.permissions.next_owner,
            Permissions::from_bits(0x0008_e000)
        );
        assert_eq!(script.creator_id, AgentKey::from(creator));
        assert_eq!(script.asset_id.map(|id| id.uuid()), Some(asset));
        assert_eq!(script.asset_type, crate::types::AssetType::ScriptText);
        assert_eq!(script.inv_type, crate::types::InventoryType::Script);
        assert_eq!(script.name, "Hello World Script");
        assert_eq!(script.description, "");
        assert_eq!(script.sale_price, LindenAmount(0));
        assert!(!script.group_owned);
        assert_eq!(script.creation_date, 1_700_000_000);

        // The second item's asset id is redacted to nil → `None`.
        assert_eq!(note.asset_id, None);
        assert_eq!(note.inv_type, crate::types::InventoryType::Notecard);
        assert_eq!(note.name, "Readme");
        assert_eq!(note.description, "a note");
        Ok(())
    }

    /// [`build_task_inventory`] writes the exact OpenSim
    /// `RequestInventoryFile` listing shape — folder header included — and
    /// [`parse_task_inventory`] reads it back item-for-item, covering a
    /// redacted (`None`) asset id, a group-owned item, and a non-default sale
    /// block: the server side serves listings the client parser accepts
    /// verbatim.
    #[test]
    fn build_task_inventory_round_trips() -> Result<(), sl_wire::WireError> {
        use crate::asset_keys::AssetKey;
        use crate::types::{AssetType, InventoryType, SaleType, TaskInventoryItem};
        use sl_types::key::{GroupKey, OwnerKey};

        let prim = ObjectKey::from(Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222));
        let creator = AgentKey::from(Uuid::from_u128(0x4444_4444_4444_4444_4444_4444_4444_4444));
        let group = GroupKey::from(Uuid::from_u128(0x6666_6666_6666_6666_6666_6666_6666_6666));
        let script = TaskInventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(0x3333_3333_3333_3333_3333_3333_3333_3333)),
            parent_task: prim,
            permissions: Permissions5 {
                base: Permissions::from_bits(0x7fff_ffff),
                owner: Permissions::from_bits(0x7fff_ffff),
                group: Permissions::from_bits(0),
                everyone: Permissions::from_bits(0),
                next_owner: Permissions::from_bits(0x0008_e000),
            },
            creator_id: creator,
            last_owner_id: creator,
            owner: OwnerKey::Agent(creator),
            group: None,
            group_owned: false,
            asset_id: Some(AssetKey::from(Uuid::from_u128(
                0x5555_5555_5555_5555_5555_5555_5555_5555,
            ))),
            asset_type: AssetType::ScriptText,
            inv_type: InventoryType::Script,
            flags: 0,
            sale_type: SaleType::Copy,
            sale_price: LindenAmount(25),
            name: "Hello World Script".to_owned(),
            description: String::new(),
            creation_date: 1_700_000_000,
        };
        let note = TaskInventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(0x7777_7777_7777_7777_7777_7777_7777_7777)),
            parent_task: prim,
            permissions: Permissions5 {
                base: Permissions::from_bits(0x0007_ffff),
                owner: Permissions::from_bits(0x0007_ffff),
                group: Permissions::from_bits(0),
                everyone: Permissions::from_bits(0),
                next_owner: Permissions::from_bits(0x0007_ffff),
            },
            creator_id: creator,
            last_owner_id: creator,
            owner: OwnerKey::Group(group),
            group: Some(group),
            group_owned: true,
            asset_id: None,
            asset_type: AssetType::Notecard,
            inv_type: InventoryType::Notecard,
            flags: 0,
            sale_type: SaleType::NotForSale,
            sale_price: LindenAmount(0),
            name: "Readme".to_owned(),
            description: "a note".to_owned(),
            creation_date: 1_700_000_001,
        };

        let listing = super::build_task_inventory(prim, &[script.clone(), note.clone()]);
        // The folder header is the OpenSim shape: the holding prim as the
        // folder id, a nil parent, the `Contents` category.
        let prim_uuid = prim.uuid();
        assert!(listing.starts_with(&format!(
            "\tinv_object\t0\n\t{{\n\t\tobj_id\t{prim_uuid}\n\
             \t\tparent_id\t00000000-0000-0000-0000-000000000000\n\
             \t\ttype\tcategory\n\t\tname\tContents|\n\t}}\n"
        )));
        let parsed = super::parse_task_inventory(listing.as_bytes())?;
        assert_eq!(parsed, vec![script, note]);
        Ok(())
    }

    /// [`RestoreItem::from_task_item`] rebuilds a parsed task item into an
    /// [`UpdateTaskInventory`](crate::Command::UpdateTaskInventory) payload: it is
    /// parented to the holding prim (`folder_id` == the object id), a name
    /// override takes effect while the rest is preserved, and — because the
    /// checksum omits the name — a rename leaves [`crc`](RestoreItem::crc)
    /// identical to the un-renamed rebuild.
    #[test]
    fn from_task_item_rebuilds_and_renames() -> Result<(), sl_wire::WireError> {
        let prim = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
        let item = Uuid::from_u128(0x3333_3333_3333_3333_3333_3333_3333_3333);
        let creator = Uuid::from_u128(0x4444_4444_4444_4444_4444_4444_4444_4444);
        let asset = Uuid::from_u128(0x5555_5555_5555_5555_5555_5555_5555_5555);
        let listing = format!(
            "\tinv_item\t0\n\t{{\n\
             \t\titem_id\t{item}\n\
             \t\tparent_id\t{prim}\n\
             \t\tpermissions 0\n\t\t{{\n\
             \t\t\tbase_mask\t7fffffff\n\
             \t\t\towner_mask\t7fffffff\n\
             \t\t\tgroup_mask\t00000000\n\
             \t\t\teveryone_mask\t00000000\n\
             \t\t\tnext_owner_mask\t0008e000\n\
             \t\t\tcreator_id\t{creator}\n\
             \t\t\tlast_owner_id\t{creator}\n\
             \t\t\tgroup_id\t00000000-0000-0000-0000-000000000000\n\
             \t\t\towner_id\t{creator}\n\
             \t\t\tgroup_owned\t0\n\t\t}}\n\
             \t\tasset_id\t{asset}\n\
             \t\ttype\tlsltext\n\
             \t\tinv_type\tscript\n\
             \t\tflags\t00000000\n\
             \t\tsale_info\t0\n\t\t{{\n\
             \t\t\tsale_type\tnot\n\
             \t\t\tsale_price\t0\n\t\t}}\n\
             \t\tname\tOld Name|\n\
             \t\tdesc\t|\n\
             \t\tcreation_date\t1700000000\n\t}}\n",
        );
        let items = super::parse_task_inventory(listing.as_bytes())?;
        let [task_item] = items.as_slice() else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "item_count".into(),
                value: items.len().to_string(),
            });
        };
        let txn = Uuid::from_u128(0x9999);
        let renamed = crate::RestoreItem::from_task_item(task_item, Some("New Name"), None, txn)?;
        let kept = crate::RestoreItem::from_task_item(task_item, None, None, txn)?;

        assert_eq!(renamed.item_id, InventoryKey::from(item));
        // Parented to the holding prim, not the source agent folder.
        assert_eq!(renamed.folder_id, InventoryFolderKey::from(prim));
        assert_eq!(renamed.name, "New Name");
        // A `None` description keeps the item's own value.
        assert_eq!(renamed.description, "");
        assert_eq!(renamed.creator_id, AgentKey::from(creator));
        // The name is not part of `LLInventoryItem::getCRC32`, so the rename does
        // not change the checksum — Second Life accepts it.
        assert_eq!(renamed.crc, kept.crc);
        assert_eq!(kept.name, "Old Name");
        Ok(())
    }

    /// A Second Life listing leaves out `group_owned` for an item that is not
    /// group-owned (the reference writes the line only when it is true), and
    /// that reads as not group-owned — it is not a missing required field.
    #[test]
    fn parse_task_inventory_reads_an_item_without_group_owned() -> Result<(), sl_wire::WireError> {
        let prim = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
        let item = Uuid::from_u128(0x3333_3333_3333_3333_3333_3333_3333_3333);
        let creator = Uuid::from_u128(0x4444_4444_4444_4444_4444_4444_4444_4444);
        let listing = format!(
            "\tinv_item\t0\n\t{{\n\
             \t\titem_id\t{item}\n\
             \t\tparent_id\t{prim}\n\
             \t\tpermissions 0\n\t\t{{\n\
             \t\t\tbase_mask\t7fffffff\n\
             \t\t\towner_mask\t7fffffff\n\
             \t\t\tgroup_mask\t00000000\n\
             \t\t\teveryone_mask\t00000000\n\
             \t\t\tnext_owner_mask\t00082000\n\
             \t\t\tcreator_id\t{creator}\n\
             \t\t\towner_id\t{creator}\n\
             \t\t\tlast_owner_id\t00000000-0000-0000-0000-000000000000\n\
             \t\t\tgroup_id\t00000000-0000-0000-0000-000000000000\n\t\t}}\n\
             \t\tasset_id\t00000000-0000-0000-0000-000000000000\n\
             \t\ttype\tlsltext\n\
             \t\tinv_type\tscript\n\
             \t\tflags\t00000000\n\
             \t\tsale_info\t0\n\t\t{{\n\
             \t\t\tsale_type\tnot\n\
             \t\t\tsale_price\t10\n\t\t}}\n\
             \t\tname\tNew Script|\n\
             \t\tdesc\t|\n\
             \t\tcreation_date\t1791000000\n\t}}\n",
        );
        let items = super::parse_task_inventory(listing.as_bytes())?;
        let [script] = items.as_slice() else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "item_count".into(),
                value: items.len().to_string(),
            });
        };
        assert!(
            !script.group_owned,
            "an absent group_owned is not group-owned"
        );
        assert_eq!(script.name, "New Script");
        Ok(())
    }

    /// A listing missing a required field is a hard error, not a coerced item.
    #[test]
    fn parse_task_inventory_rejects_missing_field() {
        // An item block with no `item_id` line.
        let listing = "\tinv_item\t0\n\t{\n\t\tflags\t00000000\n\t}\n";
        assert!(matches!(
            super::parse_task_inventory(listing.as_bytes()),
            Err(sl_wire::WireError::InvalidScalar { .. })
        ));
    }

    #[test]
    fn teleport_finish_round_trips() -> Result<(), Box<dyn std::error::Error>> {
        let dest = addr(192, 168, 7, 9, 13_001);
        let agent = AgentKey::from(Uuid::from_u128(0x7e1e));
        let info = TeleportFinishInfo {
            agent_id: agent,
            location_id: TELEPORT_FINISH_LOCATION_ID,
            dest,
            region_handle: RegionHandle(0x0003_ec00_0003_e800),
            seed: "https://seed/tp".to_owned(),
            sim_access: 21,
            teleport_flags: 0x8000_00ff,
            region_size: Some((STANDARD_REGION_SIZE_METRES, STANDARD_REGION_SIZE_METRES)),
        };
        let llsd = teleport_finish_to_llsd(&info);
        assert_eq!(
            teleport_finish_from_llsd(&llsd),
            Some(CapsTeleportFinish {
                dest,
                seed: "https://seed/tp".parse()?,
                sim_access: 21,
                teleport_flags: 0x8000_00ff,
                region_handle: Some(RegionHandle(0x0003_ec00_0003_e800)),
            })
        );
        // The fields the client does not consume are still on the wire, in the
        // reference shape (the viewer builds the destination region from them).
        let record = llsd
            .get("Info")
            .and_then(|info| info.index(0))
            .ok_or("no Info record")?;
        assert_eq!(
            record.get("AgentID").and_then(Llsd::as_uuid),
            Some(agent.uuid())
        );
        assert_eq!(record.get("LocationID").map(llsd_u32), Some(4));
        assert_eq!(record.get("RegionSizeX").map(llsd_u32), Some(256));
        assert_eq!(record.get("RegionSizeY").map(llsd_u32), Some(256));
        Ok(())
    }

    /// Second Life's `TeleportFinish` states no region size, and the builder
    /// leaves both keys out when it is given none.
    #[test]
    fn teleport_finish_without_a_region_size_omits_the_keys() -> Result<(), &'static str> {
        let info = TeleportFinishInfo {
            agent_id: AgentKey::from(Uuid::from_u128(0x7e1e)),
            location_id: super::TELEPORT_FINISH_LOCATION_ID_SECOND_LIFE,
            dest: addr(192, 168, 7, 9, 13_001),
            region_handle: RegionHandle(0x0003_ec00_0003_e800),
            seed: "https://seed/tp".to_owned(),
            sim_access: 42,
            teleport_flags: 16,
            region_size: None,
        };
        let llsd = teleport_finish_to_llsd(&info);
        let record = llsd
            .get("Info")
            .and_then(|info| info.index(0))
            .ok_or("no Info record")?;
        assert_eq!(record.get("LocationID").map(llsd_u32), Some(3));
        assert!(record.get("RegionSizeX").is_none());
        assert!(record.get("RegionSizeY").is_none());
        assert!(teleport_finish_from_llsd(&llsd).is_some());
        Ok(())
    }

    /// The event-queue `TeleportFailed` round-trips with and without its alert,
    /// and a body with no reason is not a failure report.
    #[test]
    fn teleport_failed_caps_round_trips() {
        let agent = AgentKey::from(Uuid::from_u128(0x7e1e));
        let alert = crate::AlertInfo {
            message: "RegionTPAccessBlocked".to_owned(),
            extra_params: "<llsd><map><key>_region_access</key><integer>21</integer></map></llsd>"
                .to_owned(),
        };
        let keyed = super::teleport_failed_to_caps_llsd(agent, "not allowed", Some(&alert));
        assert_eq!(
            super::teleport_failed_from_caps_llsd(&keyed),
            Some(("not allowed".to_owned(), Some(alert)))
        );
        let plain = super::teleport_failed_to_caps_llsd(agent, "no_host", None);
        assert_eq!(
            super::teleport_failed_from_caps_llsd(&plain),
            Some(("no_host".to_owned(), None))
        );
        assert_eq!(
            super::teleport_failed_from_caps_llsd(&llsd_map(vec![])),
            None
        );
    }

    /// A `TeleportFinish` without a `RegionHandle` (older servers) or with a
    /// zero one decodes with `region_handle: None`, leaving the client to fall
    /// back on the handle it requested.
    #[test]
    fn teleport_finish_without_handle_decodes_none() -> Result<(), url::ParseError> {
        let dest = addr(192, 168, 7, 9, 13_001);
        let info = llsd_map(vec![
            ("SimIP", Llsd::Binary(ipv4_octets(dest).to_vec())),
            ("SimPort", Llsd::Integer(13_001)),
            ("SeedCapability", Llsd::String("https://seed/tp".to_owned())),
            ("RegionHandle", u64_to_llsd(0)),
        ]);
        let llsd = llsd_map(vec![("Info", Llsd::Array(vec![info]))]);
        assert_eq!(
            teleport_finish_from_llsd(&llsd),
            Some(CapsTeleportFinish {
                dest,
                seed: "https://seed/tp".parse()?,
                sim_access: 0,
                teleport_flags: 0,
                region_handle: None,
            })
        );
        Ok(())
    }

    #[test]
    fn group_invite_response_body_carries_the_group() -> Result<(), String> {
        let group = GroupKey::from(Uuid::from_u128(0x9601));
        let body = super::group_invite_response_body(group);
        let parsed = sl_wire::parse_llsd_xml(&body).map_err(|error| error.to_string())?;
        // The body is the reference `{ "group": <uuid> }` — the accept / decline
        // caps differ, this payload does not.
        assert_eq!(
            parsed.get("group").and_then(Llsd::as_uuid),
            Some(group.uuid())
        );
        Ok(())
    }

    #[test]
    fn a_ban_list_names_each_banned_avatar() -> Result<(), String> {
        let group = Uuid::from_u128(0x9602);
        let banned = Uuid::from_u128(0x9603);
        let body = format!(
            "<?xml version=\"1.0\" ?><llsd><map><key>group_id</key><string>{group}</string>\
             <key>ban_list</key><map><key>{banned}</key><map><key>ban_date</key>\
             <date>2026-10-14T12:00:00Z</date></map></map></map></llsd>"
        );
        let parsed = sl_wire::parse_llsd_xml(&body).map_err(|error| error.to_string())?;
        assert_eq!(
            super::group_bans_from_caps_llsd(&parsed),
            Some(Event::GroupBans {
                group_id: GroupKey::from(group),
                bans: vec![GroupBan {
                    agent_id: AgentKey::from(banned),
                    ban_date: Some("2026-10-14T12:00:00Z".to_owned()),
                }],
            })
        );
        Ok(())
    }

    #[test]
    fn a_ban_request_names_its_action_and_avatars() -> Result<(), String> {
        let banned = AgentKey::from(Uuid::from_u128(0x9604));
        let body = super::group_ban_request_body(GroupBanAction::Unban, &[banned]);
        let parsed = sl_wire::parse_llsd_xml(&body).map_err(|error| error.to_string())?;
        assert_eq!(parsed.get("ban_action").and_then(Llsd::as_i32), Some(2));
        assert_eq!(
            parsed.get("ban_ids"),
            Some(&Llsd::Array(vec![Llsd::Uuid(banned.uuid())]))
        );
        assert_eq!(
            super::group_bans_url("https://cap", GroupKey::from(Uuid::from_u128(1))),
            "https://cap?group_id=00000000-0000-0000-0000-000000000001"
        );
        Ok(())
    }

    #[test]
    fn copy_from_notecard_body_carries_the_ids() -> Result<(), String> {
        let notecard = InventoryKey::from(Uuid::from_u128(0x0001));
        let object = ObjectKey::from(Uuid::from_u128(0x0002));
        let item = InventoryKey::from(Uuid::from_u128(0x0003));
        let body = super::copy_inventory_from_notecard_body(notecard, Some(object), item, None);
        let parsed = sl_wire::parse_llsd_xml(&body).map_err(|error| error.to_string())?;
        assert_eq!(
            parsed.get("notecard-id").and_then(Llsd::as_uuid),
            Some(notecard.uuid())
        );
        assert_eq!(
            parsed.get("object-id").and_then(Llsd::as_uuid),
            Some(object.uuid())
        );
        assert_eq!(
            parsed.get("item-id").and_then(Llsd::as_uuid),
            Some(item.uuid())
        );
        // A `None` destination folder is a nil id — "let the simulator choose".
        assert_eq!(
            parsed.get("folder-id").and_then(Llsd::as_uuid),
            Some(Uuid::nil())
        );
        // An agent-inventory notecard (no holding prim) sends a nil object id.
        let agent_body = super::copy_inventory_from_notecard_body(notecard, None, item, None);
        let agent_parsed =
            sl_wire::parse_llsd_xml(&agent_body).map_err(|error| error.to_string())?;
        assert_eq!(
            agent_parsed.get("object-id").and_then(Llsd::as_uuid),
            Some(Uuid::nil())
        );
        Ok(())
    }

    #[test]
    fn enable_simulator_round_trips() {
        let sim = addr(10, 0, 0, 5, 9000);
        let handle = 0x0003_e800_0003_e800;
        let llsd = enable_simulator_to_caps_llsd(handle, sim, Some((256, 256)));
        assert_eq!(enable_simulator_from_caps_llsd(&llsd), Some((handle, sim)));
    }

    /// Second Life names no region size, in an announcement or in a crossing:
    /// the keys are absent rather than zero, and the body still reads back.
    #[test]
    fn a_neighbour_without_a_region_size_omits_the_keys() -> Result<(), Box<dyn std::error::Error>>
    {
        let sim = addr(10, 0, 0, 5, 9000);
        let handle = 0x0003_e800_0003_e800;
        let llsd = enable_simulator_to_caps_llsd(handle, sim, None);
        assert_eq!(enable_simulator_from_caps_llsd(&llsd), Some((handle, sim)));
        let info = llsd
            .get("SimulatorInfo")
            .and_then(|block| block.index(0))
            .ok_or("the SimulatorInfo block")?;
        assert_eq!(info.get("RegionSizeX"), None);
        assert_eq!(info.get("RegionSizeY"), None);

        let crossed = crossed_region_to_caps_llsd(&CrossedRegionInfo {
            agent_id: AgentKey::from(Uuid::from_u128(1)),
            session_id: Uuid::from_u128(2),
            region_handle: RegionHandle(handle),
            dest: sim,
            seed: "https://seed/x".to_owned(),
            position: RegionCoordinates::new(254.0, 10.0, 90.0),
            look_at: Vector {
                x: -1.0,
                y: 0.0,
                z: 0.0,
            },
            region_size: None,
        });
        assert_eq!(
            crossed_region_from_caps_llsd(&crossed),
            Some((handle, sim, "https://seed/x".parse()?))
        );
        let region = crossed
            .get("RegionData")
            .and_then(|block| block.index(0))
            .ok_or("the RegionData block")?;
        assert_eq!(region.get("RegionSizeX"), None);
        assert_eq!(region.get("RegionSizeY"), None);
        Ok(())
    }

    /// The `RegionData` half round-trips through this workspace's own parser,
    /// and the two blocks only the reference viewer reads — `AgentData` (which
    /// it checks against its own agent before accepting the message at all)
    /// and `Info` — carry what they were given.
    #[test]
    fn crossed_region_round_trips() -> Result<(), Box<dyn std::error::Error>> {
        let dest = addr(10, 0, 0, 6, 9001);
        let handle = RegionHandle(0x0003_ec00_0003_e800);
        let agent_id = AgentKey::from(Uuid::from_u128(0xc0551));
        let session_id = Uuid::from_u128(0x005e_5510);
        let info = CrossedRegionInfo {
            agent_id,
            session_id,
            region_handle: handle,
            dest,
            seed: "https://seed/x".to_owned(),
            position: RegionCoordinates::new(4.0, 128.0, 31.0),
            look_at: Vector {
                x: 0.0,
                y: -1.5,
                z: 0.0,
            },
            region_size: Some((256, 256)),
        };
        let llsd = crossed_region_to_caps_llsd(&info);
        assert_eq!(
            crossed_region_from_caps_llsd(&llsd),
            Some((handle.0, dest, "https://seed/x".parse()?))
        );
        let agent = llsd
            .get("AgentData")
            .and_then(|block| block.index(0))
            .ok_or("the AgentData block")?;
        assert_eq!(agent.get("AgentID"), Some(&Llsd::Uuid(agent_id.uuid())));
        assert_eq!(agent.get("SessionID"), Some(&Llsd::Uuid(session_id)));
        let placement = llsd
            .get("Info")
            .and_then(|block| block.index(0))
            .ok_or("the Info block")?;
        assert_eq!(
            placement.get("Position"),
            Some(&region_coords_to_llsd(info.position))
        );
        assert_eq!(
            placement.get("LookAt"),
            Some(&vec3_to_llsd((0.0, -1.5, 0.0)))
        );
        let region = llsd
            .get("RegionData")
            .and_then(|block| block.index(0))
            .ok_or("the RegionData block")?;
        assert_eq!(region.get("RegionSizeX"), Some(&u32_to_llsd(256)));
        assert_eq!(region.get("RegionSizeY"), Some(&u32_to_llsd(256)));
        Ok(())
    }

    #[test]
    fn establish_agent_communication_round_trips() -> Result<(), url::ParseError> {
        let sim = addr(10, 0, 0, 7, 9002);
        let agent = AgentKey::from(Uuid::from_u128(0xeac));
        let llsd = establish_agent_communication_to_llsd(agent, sim, "https://seed/eac");
        assert_eq!(
            establish_agent_communication_from_llsd(&llsd),
            Some((sim, "https://seed/eac".parse()?))
        );
        assert_eq!(
            llsd.get("agent-id").and_then(Llsd::as_uuid),
            Some(agent.uuid())
        );
        Ok(())
    }

    #[test]
    fn server_appearance_update_round_trips() {
        let with_error = Event::ServerAppearanceUpdate {
            success: false,
            error: Some("stale COF".to_owned()),
            expected_cof_version: Some(7),
        };
        assert_eq!(
            server_appearance_update_from_llsd(&server_appearance_update_to_llsd(&with_error)),
            with_error
        );
        let ok = Event::ServerAppearanceUpdate {
            success: true,
            error: None,
            expected_cof_version: None,
        };
        assert_eq!(
            server_appearance_update_from_llsd(&server_appearance_update_to_llsd(&ok)),
            ok
        );
    }

    #[test]
    fn parcel_info_round_trips() -> Result<(), sl_wire::WireError> {
        let info = ParcelInfo {
            sequence_id: 7,
            request_result: ParcelRequestResult::Multiple,
            snap_selection: true,
            self_count: 1,
            other_count: 2,
            public_count: 3,
            local_id: sl_wire::RegionLocalParcelId(42),
            owner: sl_types::key::OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0x11))),
            group: Some(GroupKey::from(Uuid::from_u128(0x22))),
            auction_id: 0xdead_beef,
            claim_date: 1_700_000_000,
            claim_price: LindenAmount(100),
            rent_price: LindenAmount(5),
            aabb_min: RegionCoordinates::new(1.0, 2.0, 3.0),
            aabb_max: RegionCoordinates::new(4.0, 5.0, 6.0),
            area: LandArea(1024),
            bitmap: vec![1, 2, 3, 4],
            status: ParcelStatus::Abandoned,
            category: ParcelCategory::Commercial,
            max_prims: 500,
            sim_wide_max_prims: 1000,
            sim_wide_total_prims: 800,
            total_prims: 50,
            owner_prims: 30,
            group_prims: 10,
            other_prims: 10,
            selected_prims: 2,
            parcel_prim_bonus: 1.5,
            other_clean_time: 60,
            // 0x04 is FOR_SALE, so the sale price survives the round trip.
            raw_parcel_flags: 0x8000_0005,
            sale_price: Some(LindenAmount(999)),
            name: "Test Parcel".to_owned(),
            description: "A description".to_owned(),
            music_url: Some(sl_wire::url_from_wire("MusicURL", "http://music")?),
            media_url: Some(sl_wire::url_from_wire("MediaURL", "http://media")?),
            media_id: Some(TextureKey::from(Uuid::from_u128(0x33))),
            media_auto_scale: true,
            auth_buyer_id: Some(AgentKey::from(Uuid::from_u128(0x44))),
            snapshot_id: Some(TextureKey::from(Uuid::from_u128(0x55))),
            pass_price: LindenAmount(25),
            pass_hours: 2.0,
            user_location: RegionCoordinates::new(10.0, 20.0, 30.0),
            user_look_at: Direction::new(0.0, 1.0, 0.0),
            landing_type: LandingType::LandingPoint,
            region_push_override: true,
            region_deny_anonymous: false,
            region_deny_identified: true,
            region_deny_transacted: false,
            region_deny_age_unverified: true,
            region_allow_access_override: true,
            parcel_environment_version: 3,
            region_allow_environment_override: false,
            see_avs: Some(true),
            any_av_sounds: Some(false),
            group_av_sounds: Some(true),
            media_data: Some(crate::ParcelMediaData {
                description: "A film".to_owned(),
                media_type: "video/mp4".to_owned(),
                width: 640,
                height: 480,
                looping: true,
            }),
            media_sharing: Some(crate::ParcelMediaSharing {
                current_url: "http://media/now".to_owned(),
                allow_navigate: true,
                prevent_camera_zoom: false,
                url_timeout: 1.5,
            }),
            obscure_moap: Some(true),
        };
        assert_eq!(
            parcel_info_from_llsd(&parcel_info_to_llsd(&info)?),
            Some(info.clone())
        );
        // The simulator's encoder carries the same CAPS-only fields: a fake
        // grid that sent them through the other one lost them silently. And it
        // writes each grid's own wire types, all of which the client reads back
        // to the same record.
        let read_back = |parcel: ParcelInfo| {
            (
                parcel.see_avs,
                parcel.any_av_sounds,
                parcel.group_av_sounds,
                parcel.media_data,
                parcel.media_sharing,
                parcel.obscure_moap,
                parcel.claim_date,
                parcel.auction_id,
                parcel.media_auto_scale,
            )
        };
        for dialect in [ParcelLlsdDialect::SecondLife, ParcelLlsdDialect::OpenSim] {
            let body = parcel_properties_to_llsd(&info, dialect);
            assert_eq!(
                parcel_info_from_llsd(&body).map(read_back),
                Some(read_back(info.clone())),
                "{dialect:?}"
            );
            let data = body.get("ParcelData").and_then(|block| block.index(0));
            let field = |key: &str| data.and_then(|data| data.get(key)).cloned();
            let media = body.get("MediaData").and_then(|block| block.index(0));
            let media_loop = media.and_then(|media| media.get("MediaLoop")).cloned();
            match dialect {
                ParcelLlsdDialect::SecondLife => {
                    assert_eq!(field("ClaimDate"), Some(Llsd::Integer(1_700_000_000)));
                    assert_eq!(field("MediaAutoScale"), Some(Llsd::Integer(1)));
                    assert_eq!(media_loop, Some(Llsd::Integer(1)));
                    assert!(matches!(field("AuctionID"), Some(Llsd::Binary(_))));
                }
                ParcelLlsdDialect::OpenSim => {
                    assert_eq!(
                        field("ClaimDate"),
                        Some(Llsd::Date("2023-11-14T22:13:20Z".to_owned()))
                    );
                    assert_eq!(field("MediaAutoScale"), Some(Llsd::Boolean(true)));
                    assert_eq!(media_loop, Some(Llsd::Boolean(true)));
                    assert!(matches!(field("AuctionID"), Some(Llsd::Integer(_))));
                }
            }
        }
        Ok(())
    }

    /// The four things an `ExtEnvironment` reply says, in the shapes the two
    /// grids send them: OpenSim's bare acceptance of a set and of a reset are
    /// not decode failures, and a refusal carries its reason.
    #[test]
    fn an_environment_reply_is_settings_an_acceptance_or_a_refusal() {
        use super::{
            EnvironmentReply, environment_reply_from_llsd, environment_reply_needs_refetch,
        };

        let map = |entries: Vec<(&str, Llsd)>| super::llsd_map(entries);
        let inherited = map(vec![
            ("success", Llsd::Boolean(true)),
            ("parcel_id", Llsd::Integer(1)),
            (
                "environment",
                map(vec![
                    ("is_default", Llsd::Boolean(true)),
                    ("parcel_id", Llsd::Integer(1)),
                ]),
            ),
        ]);
        assert!(matches!(
            environment_reply_from_llsd(&inherited),
            EnvironmentReply::Settings(settings) if settings.parcel_id == 1
        ));
        assert!(!environment_reply_needs_refetch(&inherited));

        let set_on_opensim = map(vec![("success", Llsd::Boolean(true))]);
        let reset_on_opensim = map(vec![
            ("regionID", Llsd::Uuid(Uuid::from_u128(1))),
            ("messageID", Llsd::Uuid(Uuid::nil())),
            ("success", Llsd::Boolean(true)),
        ]);
        for accepted in [&set_on_opensim, &reset_on_opensim] {
            assert_eq!(
                environment_reply_from_llsd(accepted),
                EnvironmentReply::Accepted
            );
            assert!(environment_reply_needs_refetch(accepted));
        }

        let refused = map(vec![
            ("success", Llsd::Boolean(false)),
            (
                "message",
                Llsd::String("Insufficient estate permissions".to_owned()),
            ),
        ]);
        assert_eq!(
            environment_reply_from_llsd(&refused),
            EnvironmentReply::Refused("Insufficient estate permissions".to_owned())
        );
        assert_eq!(
            environment_reply_from_llsd(&map(Vec::new())),
            EnvironmentReply::Malformed
        );
    }

    /// The answer to a kept friendship offer names the offerer, and the
    /// accept the accepter's own name, quoted and escaped as the reference
    /// escapes it.
    #[test]
    fn a_friendship_answer_names_the_offerer() {
        let from = sl_types::key::FriendKey::from(Uuid::from_u128(0x0a));
        assert_eq!(
            super::friendship_answer_url("https://cap/x", from, None),
            "https://cap/x?from=00000000-0000-0000-0000-00000000000a"
        );
        assert_eq!(
            super::friendship_answer_url("https://cap/x", from, Some("Ann Ö-Tester")),
            "https://cap/x?from=00000000-0000-0000-0000-00000000000a&agent_name=%22Ann%20%C3%96-Tester%22"
        );
    }

    /// Second Life's answer: an array holding the array of records, each with
    /// a nil `transaction-id` and the message's id under `asset_id`.
    #[test]
    fn offline_messages_as_second_life_sends_them() {
        let record = |dialog: ImDialog, asset: u128| {
            super::llsd_map(vec![
                ("from_agent_id", Llsd::Uuid(Uuid::from_u128(0xa1))),
                ("to_agent_id", Llsd::Uuid(Uuid::from_u128(0xa2))),
                ("dialog", Llsd::Integer(i32::from(dialog.to_u8()))),
                ("transaction-id", Llsd::Uuid(Uuid::nil())),
                ("asset_id", Llsd::Uuid(Uuid::from_u128(asset))),
                ("message", Llsd::String("kept".to_owned())),
            ])
        };
        let body = Llsd::Array(vec![Llsd::Array(vec![
            record(ImDialog::Message, 0xb1),
            record(ImDialog::FromTask, 0xb2),
            record(ImDialog::FriendshipOffered, 0xb3),
        ])]);
        let ids: Vec<Uuid> = offline_messages_from_llsd(&body)
            .iter()
            .map(|im| im.id)
            .collect();
        assert_eq!(
            ids,
            vec![Uuid::from_u128(0xb1), Uuid::from_u128(0xb2), Uuid::nil()]
        );
        assert!(offline_messages_from_llsd(&Llsd::Array(Vec::new())).is_empty());
    }

    /// What Second Life keeps of an invitation, an inventory offer and a
    /// notice reads as the same message over UDP: the group as the
    /// invitation's sender, the offer's transaction id, and the notice's
    /// group and attachment in the UDP bucket.
    #[test]
    fn kept_records_read_as_their_udp_messages() -> Result<(), String> {
        let group = Uuid::from_u128(0x6a);
        let record = |dialog: ImDialog, asset: Uuid, bucket: &[u8]| {
            super::llsd_map(vec![
                ("from_agent_id", Llsd::Uuid(Uuid::from_u128(0xa1))),
                ("from_agent_name", Llsd::String("inviter".to_owned())),
                ("dialog", Llsd::Integer(i32::from(dialog.to_u8()))),
                ("from_group", Llsd::Boolean(false)),
                ("transaction-id", Llsd::Uuid(Uuid::nil())),
                ("asset_id", Llsd::Uuid(asset)),
                ("message", Llsd::String("subject|body".to_owned())),
                ("binary_bucket", Llsd::Binary(bucket.to_vec())),
            ])
        };
        let mut invite_bucket = vec![0_u8; 4];
        invite_bucket.extend_from_slice(Uuid::nil().as_bytes());
        let body = Llsd::Array(vec![Llsd::Array(vec![
            record(ImDialog::GroupInvitation, group, &invite_bucket),
            record(ImDialog::InventoryOffered, Uuid::from_u128(0xb4), &[7]),
            record(ImDialog::GroupNotice, group, b"7|0|a notecard"),
            record(ImDialog::GroupNoticeRequested, group, &[0]),
        ])]);
        let ims = offline_messages_from_llsd(&body);
        let [invitation, offer, notice, plain] = ims.as_slice() else {
            return Err(format!("four messages expected, read {}", ims.len()));
        };
        let invited = invitation
            .group_invitation()
            .ok_or("the invitation reads as one")?;
        assert_eq!(invited.group_id.uuid(), group);
        assert!(invitation.from_group);
        assert!(invitation.id.is_nil());
        assert_eq!(offer.id, Uuid::from_u128(0xb4));
        let notice = notice.group_notice().ok_or("the notice reads as one")?;
        assert_eq!(notice.group_id.uuid(), group);
        let attachment = notice.attachment.ok_or("the notice has its notecard")?;
        assert_eq!(attachment.item_name, "a notecard");
        assert_eq!(attachment.asset_type.to_code(), 7);
        let plain = plain.group_notice().ok_or("the second notice reads too")?;
        assert_eq!(plain.group_id.uuid(), group);
        assert!(plain.attachment.is_none());
        Ok(())
    }

    #[test]
    fn offline_messages_round_trip() {
        let messages = vec![InstantMessage {
            from_agent_id: AgentKey::from(Uuid::from_u128(0xa1)),
            from_agent_name: "Sender Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xa2)),
            dialog: ImDialog::FromTask,
            from_group: false,
            region_id: Some(Uuid::from_u128(0xa3)),
            position: RegionCoordinates::new(128.0, 64.0, 32.0),
            offline: true,
            timestamp: Some(1_700_000_500),
            id: Uuid::from_u128(0xa4),
            parent_estate_id: 1,
            message: "stored while offline".to_owned(),
            binary_bucket: vec![9, 8, 7],
        }];
        assert_eq!(
            offline_messages_from_llsd(&offline_messages_to_llsd(&messages)),
            messages
        );
        // Nothing kept is an empty array, not an array holding an empty one.
        assert_eq!(offline_messages_to_llsd(&[]), Llsd::Array(Vec::new()));
        assert_eq!(
            offline_messages_from_llsd(&Llsd::Array(Vec::new())),
            Vec::new()
        );
    }

    #[test]
    fn chatterbox_invitation_round_trips() {
        let event = Event::ConferenceInvited {
            session_id: Uuid::from_u128(0xb1),
            from_agent_id: AgentKey::from(Uuid::from_u128(0xb2)),
            from_name: "Inviter Resident".to_owned(),
            dialog: ImDialog::SessionGroupStart,
            session: ChatSessionKind::Group {
                group_id: GroupKey::from(Uuid::from_u128(0xb1)),
            },
            session_name: "The Group".to_owned(),
            message: "join us".to_owned(),
            channel: InviteChannel::Text,
            region_id: Uuid::from_u128(0xb3),
            position: RegionCoordinates::new(12.0, 34.0, 56.0),
            parent_estate_id: 2,
            timestamp: Some(1_700_001_000),
            binary_bucket: vec![1, 2, 3, 4, 5],
        };
        assert_eq!(
            chatterbox_invitation_from_llsd(&chatterbox_invitation_to_llsd(&event)),
            Some(event)
        );
    }

    /// A voice invitation keeps its channel through the body: one to both
    /// channels with the text fields, a voice-only one with just the session
    /// and inviter, which is all a voice body carries.
    #[test]
    fn chatterbox_voice_invitation_round_trips() {
        let both = Event::ConferenceInvited {
            session_id: Uuid::from_u128(0xc1),
            from_agent_id: AgentKey::from(Uuid::from_u128(0xc2)),
            from_name: "Inviter Resident".to_owned(),
            dialog: ImDialog::SessionConferenceStart,
            session: ChatSessionKind::Conference {
                id: ImSessionId::from(Uuid::from_u128(0xc1)),
            },
            session_name: "A Chat".to_owned(),
            message: "talk?".to_owned(),
            channel: InviteChannel::Both,
            region_id: Uuid::from_u128(0xc3),
            position: RegionCoordinates::new(1.0, 2.0, 3.0),
            parent_estate_id: 1,
            timestamp: Some(1_700_002_000),
            binary_bucket: Vec::new(),
        };
        assert_eq!(
            chatterbox_invitation_from_llsd(&chatterbox_invitation_to_llsd(&both)),
            Some(both)
        );
        let voice = Event::ConferenceInvited {
            session_id: Uuid::from_u128(0xd1),
            from_agent_id: AgentKey::from(Uuid::from_u128(0xd2)),
            from_name: "Caller Resident".to_owned(),
            dialog: ImDialog::SessionConferenceStart,
            session: ChatSessionKind::Group {
                group_id: GroupKey::from(Uuid::from_u128(0xd1)),
            },
            session_name: "The Group".to_owned(),
            message: String::new(),
            channel: InviteChannel::Voice,
            region_id: Uuid::nil(),
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            parent_estate_id: 0,
            timestamp: None,
            binary_bucket: Vec::new(),
        };
        let body = chatterbox_invitation_to_llsd(&voice);
        assert!(body.get("instantmessage").is_none());
        assert_eq!(chatterbox_invitation_from_llsd(&body), Some(voice));
    }

    /// A voice invitation whose `invitation_type` is the reference's
    /// `P2P_CHAT_SESSION` is a 1:1 call with the caller, not a conference
    /// under the call's session id.
    #[test]
    fn a_p2p_voice_invitation_is_a_call_with_the_caller() -> Result<(), String> {
        let caller = AgentKey::from(Uuid::from_u128(0xd4));
        let call = Event::ConferenceInvited {
            session_id: Uuid::from_u128(0xd3),
            from_agent_id: caller,
            from_name: "Caller Resident".to_owned(),
            dialog: ImDialog::SessionConferenceStart,
            session: ChatSessionKind::Direct { peer: caller },
            session_name: String::new(),
            message: String::new(),
            channel: InviteChannel::Voice,
            region_id: Uuid::nil(),
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            parent_estate_id: 0,
            timestamp: None,
            binary_bucket: Vec::new(),
        };
        let body = chatterbox_invitation_to_llsd(&call);
        assert_eq!(
            body.get("voice")
                .and_then(|voice| voice.get("invitation_type"))
                .and_then(Llsd::as_i32),
            Some(2)
        );
        assert_eq!(chatterbox_invitation_from_llsd(&body), Some(call));
        // The same body without the type is a conference, as the reference
        // reads every voice invitation that is not a 1:1 call.
        let Llsd::Map(mut map) = body else {
            return Err("an invitation body is a map".to_owned());
        };
        let _voice = map.insert("voice".to_owned(), Llsd::Map(HashMap::new()));
        let Some(Event::ConferenceInvited { session, .. }) =
            chatterbox_invitation_from_llsd(&Llsd::Map(map))
        else {
            return Err("the untyped body still decodes".to_owned());
        };
        assert_eq!(
            session,
            ChatSessionKind::Conference {
                id: ImSessionId::from(Uuid::from_u128(0xd3))
            }
        );
        Ok(())
    }

    #[test]
    fn chat_session_request_round_trips() -> Result<(), String> {
        let session_id = Uuid::from_u128(0xe1);
        for method in [
            crate::CHAT_SESSION_ACCEPT,
            crate::CHAT_SESSION_DECLINE,
            crate::CHAT_SESSION_DECLINE_P2P_VOICE,
            crate::CHAT_SESSION_FETCH_HISTORY,
        ] {
            let body = sl_wire::parse_llsd_xml(&chat_session_request_body(method, session_id))
                .map_err(|error| error.to_string())?;
            assert_eq!(
                chat_session_request_from_llsd(&body),
                Some((method.to_owned(), session_id))
            );
        }
        Ok(())
    }

    #[test]
    fn chat_session_roster_round_trips() {
        let roster = vec![
            AgentKey::from(Uuid::from_u128(0xe2)),
            AgentKey::from(Uuid::from_u128(0xe3)),
        ];
        let mut parsed = chat_session_roster_from_llsd(&chat_session_roster_to_llsd(&roster));
        parsed.sort();
        assert_eq!(parsed, roster);
    }

    #[test]
    fn session_history_round_trips() {
        let history = vec![
            ServerHistoryMessage {
                sender: AgentKey::from(Uuid::from_u128(0xe4)),
                sender_name: "Speaker One".to_owned(),
                text: "first message".to_owned(),
                timestamp: Some(1_700_002_000),
            },
            ServerHistoryMessage {
                sender: AgentKey::from(Uuid::from_u128(0xe5)),
                sender_name: "Speaker Two".to_owned(),
                text: "second, undated".to_owned(),
                timestamp: None,
            },
        ];
        assert_eq!(
            session_history_from_llsd(&session_history_to_llsd(&history)),
            history
        );
    }

    #[test]
    fn agent_list_updates_round_trip() -> Result<(), String> {
        let session_id = Uuid::from_u128(0xe6);
        let entry = |agent: u128, transition, voice, legacy: bool| ChatSessionAgentUpdate {
            agent: AgentKey::from(Uuid::from_u128(agent)),
            transition,
            can_voice_chat: voice,
            is_moderator: (!legacy).then_some(false),
            text_muted: None,
            voice_muted: None,
            legacy,
        };
        // A member who stays but has no voice is not one who left.
        let modern = vec![
            entry(0xe7, Some(SessionTransition::Enter), Some(true), false),
            entry(0xe8, Some(SessionTransition::Enter), Some(false), false),
            entry(0xe9, Some(SessionTransition::Leave), None, false),
        ];
        let (parsed_session, parsed) =
            agent_list_updates_from_llsd(&agent_list_updates_to_llsd(session_id, &modern))
                .ok_or_else(|| "an agent_updates map decodes".to_owned())?;
        assert_eq!(parsed_session, session_id);
        assert_eq!(parsed, modern);
        let old = vec![entry(0xea, Some(SessionTransition::Leave), None, true)];
        let (_session, parsed) =
            agent_list_updates_from_llsd(&agent_list_updates_to_llsd(session_id, &old))
                .ok_or_else(|| "an updates map decodes".to_owned())?;
        assert_eq!(parsed, old);
        Ok(())
    }

    #[test]
    fn a_refused_session_start_and_an_event_reply_decode() -> Result<(), String> {
        let asked = Uuid::from_u128(0xeb);
        let refused = sl_wire::parse_llsd_xml(&format!(
            "<llsd><map><key>temp_session_id</key><uuid>{asked}</uuid>\
             <key>success</key><boolean>0</boolean>\
             <key>error</key><string>not a member</string></map></llsd>"
        ))
        .map_err(|error| error.to_string())?;
        assert_eq!(
            super::chatterbox_session_start_reply_from_llsd(&refused),
            Some(Event::ChatSessionStarted {
                temp_session_id: crate::ImSessionId::from(asked),
                session_id: crate::ImSessionId::from(asked),
                success: false,
                session_name: String::new(),
                voice_enabled: false,
                error: "not a member".to_owned(),
            })
        );
        let reply = sl_wire::parse_llsd_xml(&format!(
            "<llsd><map><key>session_id</key><uuid>{asked}</uuid>\
             <key>success</key><boolean>0</boolean>\
             <key>event</key><string>message</string>\
             <key>error</key><string>generic</string></map></llsd>"
        ))
        .map_err(|error| error.to_string())?;
        assert_eq!(
            super::chatterbox_session_event_reply_from_llsd(&reply),
            Event::ChatSessionEventReply {
                session_id: asked,
                success: false,
                event: "message".to_owned(),
                error: "generic".to_owned(),
            }
        );
        Ok(())
    }

    #[test]
    fn agent_list_updates_read_moderation_and_the_old_map() -> Result<(), String> {
        let agent = Uuid::from_u128(0xe9);
        let body = sl_wire::parse_llsd_xml(&format!(
            "<llsd><map><key>session_id</key><uuid>{session}</uuid>\
             <key>agent_updates</key><map><key>{agent}</key><map>\
             <key>info</key><map><key>is_moderator</key><boolean>1</boolean>\
             <key>mutes</key><map><key>text</key><boolean>1</boolean></map></map>\
             </map></map></map></llsd>",
            session = Uuid::from_u128(0xea),
        ))
        .map_err(|error| error.to_string())?;
        let (_session, parsed) = agent_list_updates_from_llsd(&body)
            .ok_or_else(|| "an agent_updates map decodes".to_owned())?;
        assert_eq!(
            parsed,
            vec![ChatSessionAgentUpdate {
                agent: AgentKey::from(agent),
                transition: None,
                can_voice_chat: None,
                is_moderator: Some(true),
                text_muted: Some(true),
                voice_muted: None,
                legacy: false,
            }]
        );
        let old = sl_wire::parse_llsd_xml(&format!(
            "<llsd><map><key>updates</key><map><key>{agent}</key><string>LEAVE</string>\
             </map></map></llsd>"
        ))
        .map_err(|error| error.to_string())?;
        let (_session, parsed) = agent_list_updates_from_llsd(&old)
            .ok_or_else(|| "an updates map decodes".to_owned())?;
        assert_eq!(
            parsed.first().map(|entry| (entry.transition, entry.legacy)),
            Some((Some(SessionTransition::Leave), true))
        );
        Ok(())
    }

    #[test]
    fn group_memberships_round_trip() -> Result<(), sl_wire::WireError> {
        let event = Event::GroupMemberships(vec![GroupMembership {
            group_id: GroupKey::from(Uuid::from_u128(0xc1)),
            group_powers: 0x0000_0001_0000_00ff,
            accept_notices: true,
            group_insignia_id: TextureKey::from(Uuid::from_u128(0xc2)),
            contribution: LandArea(128),
            group_name: "Test Group".to_owned(),
        }]);
        assert_eq!(
            group_memberships_from_caps_llsd(&group_memberships_to_caps_llsd(&event)?),
            Some(event)
        );
        Ok(())
    }

    #[test]
    fn group_members_round_trip() -> Result<(), sl_wire::WireError> {
        // Members already sorted by agent id, request id nil, count == roster
        // length — the shape the parser reconstructs.
        let event = Event::GroupMembers {
            group_id: GroupKey::from(Uuid::from_u128(0xd0)),
            request_id: Uuid::nil(),
            member_count: 2,
            members: vec![
                GroupMember {
                    agent_id: AgentKey::from(Uuid::from_u128(0xd1)),
                    contribution: LandArea(10),
                    online_status: "Online".to_owned(),
                    agent_powers: 0x0000_0002_0000_0000,
                    title: "Owner".to_owned(),
                    is_owner: true,
                },
                GroupMember {
                    agent_id: AgentKey::from(Uuid::from_u128(0xd2)),
                    contribution: LandArea(0),
                    online_status: "Offline".to_owned(),
                    agent_powers: 7,
                    title: "Member".to_owned(),
                    is_owner: false,
                },
            ],
        };
        assert_eq!(
            group_members_from_caps_llsd(&group_members_to_caps_llsd(&event)?),
            Some(event)
        );
        Ok(())
    }

    /// A fully-populated inventory item in the AIS/CAPS shape (nested
    /// permissions + sale info), used by the descendents and AIS round-trips.
    fn sample_item(seed: u128) -> InventoryItem {
        InventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(seed)),
            folder_id: InventoryFolderKey::from(Uuid::from_u128(seed.wrapping_add(0x100))),
            name: "An Item".to_owned(),
            description: "desc".to_owned(),
            asset_id: Uuid::from_u128(seed.wrapping_add(0x200)),
            item_type: 6,
            inv_type: 6,
            flags: 0x8000_0001,
            sale_type: 2,
            sale_price: Some(LindenAmount(50)),
            creation_date: 1_700_002_000,
            owner: sl_types::key::OwnerKey::Agent(AgentKey::from(Uuid::from_u128(
                seed.wrapping_add(0x300),
            ))),
            last_owner_id: Uuid::from_u128(seed.wrapping_add(0x400)),
            creator_id: AgentKey::from(Uuid::from_u128(seed.wrapping_add(0x500))),
            group: Some(GroupKey::from(Uuid::from_u128(seed.wrapping_add(0x600)))),
            permissions: Permissions5 {
                base: Permissions::from_bits(0x7fff_ffff),
                owner: Permissions::from_bits(0x0008_0000),
                group: Permissions::NONE,
                everyone: Permissions::from_bits(0x0002_0000),
                next_owner: Permissions::from_bits(0x0008_2000),
            },
        }
    }

    /// A folder for the AIS3 listing tests.
    fn listing_folder(id: u128, parent: u128, name: &str, version: i32) -> InventoryFolder {
        InventoryFolder {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
            parent_id: crate::types::optional_key_from_wire(Uuid::from_u128(parent)),
            name: name.to_owned(),
            folder_type: -1,
            version,
        }
    }

    /// An AIS3 fetch reply, nested one level per level of the listing as the
    /// real service sends it, yields one `InventoryDescendents` per folder the
    /// listing opened — the fetched folder first, carrying its version and a
    /// descendent count of what it lists — and none for a sub-folder it did not
    /// open, which must stay unloaded.
    #[test]
    fn an_ais3_fetch_reply_lists_each_opened_folder() -> Result<(), sl_wire::WireError> {
        let opened_item = sample_item(0xa10);
        let root_item = sample_item(0xa20);
        let listing = InventoryListing {
            folder: listing_folder(0xa0, 0x1, "Root", 7),
            children: Some(InventoryListingChildren {
                folders: vec![
                    InventoryListing {
                        folder: listing_folder(0xa1, 0xa0, "Opened", 3),
                        children: Some(InventoryListingChildren {
                            folders: Vec::new(),
                            items: vec![opened_item.clone()],
                        }),
                    },
                    InventoryListing::unlisted(listing_folder(0xa2, 0xa0, "Closed", 9)),
                ],
                items: vec![root_item.clone()],
            }),
        };
        let events = super::ais_folder_listing_from_llsd(
            &super::ais_category_children_reply_to_llsd(&listing)?,
        );
        let [root, opened] = events.as_slice() else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "listing_count".into(),
                value: events.len().to_string(),
            });
        };
        let Event::InventoryDescendents {
            folder_id,
            version,
            descendents,
            folders,
            items,
        } = root
        else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "root_event".into(),
                value: format!("{root:?}"),
            });
        };
        assert_eq!(*folder_id, InventoryFolderKey::from(Uuid::from_u128(0xa0)));
        assert_eq!(*version, 7);
        assert_eq!(*descendents, 3, "two sub-folders and one item");
        assert_eq!(folders.len(), 2);
        assert_eq!(items, &vec![root_item]);
        let Event::InventoryDescendents {
            folder_id, items, ..
        } = opened
        else {
            return Err(sl_wire::WireError::InvalidScalar {
                field: "opened_event".into(),
                value: format!("{opened:?}"),
            });
        };
        assert_eq!(*folder_id, InventoryFolderKey::from(Uuid::from_u128(0xa1)));
        assert_eq!(items, &vec![opened_item]);
        Ok(())
    }

    /// A reply with no `_embedded` (a mutation's echo of a folder, or a folder
    /// the listing did not open) lists nothing, so nothing is marked loaded.
    #[test]
    fn an_unopened_folder_lists_nothing() {
        let listing = InventoryListing::unlisted(listing_folder(0xb0, 0x1, "Closed", 2));
        let reply = super::ais_category_children_reply_to_llsd(&listing);
        assert!(
            reply.is_ok_and(|reply| super::ais_folder_listing_from_llsd(&reply).is_empty()),
            "an unopened folder must yield no listing"
        );
    }

    #[test]
    fn inventory_descendents_round_trip() -> Result<(), sl_wire::WireError> {
        let events = vec![Event::InventoryDescendents {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0xe0)),
            version: 4,
            descendents: 2,
            folders: vec![InventoryFolder {
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0xe1)),
                parent_id: crate::types::optional_key_from_wire(Uuid::from_u128(0xe0)),
                name: "Sub".to_owned(),
                folder_type: -1,
                version: 3,
            }],
            items: vec![sample_item(0xe2)],
        }];
        assert_eq!(
            inventory_descendents_from_llsd(&inventory_descendents_to_llsd(&events)?),
            events
        );
        Ok(())
    }

    #[test]
    fn inventory_descendents_parses_string_encoded_uuids() {
        // Second Life's `FetchInventoryDescendents2` encodes the nested category /
        // item ids as LLSD `string` (only the top-level folder envelope uses
        // `uuid`), unlike OpenSim which uses `uuid` throughout. A strict `uuid`
        // read would coerce every Second Life sub-folder / item id to nil, and the
        // parser's nil-id placeholder filter would then drop the whole folder's
        // contents — so the lenient parse must accept the string form.
        let folder_id = Uuid::from_u128(0xA0);
        let item_id = Uuid::from_u128(0xA1);
        let asset_id = Uuid::from_u128(0xA2);
        let sub_id = Uuid::from_u128(0xA3);
        let item = super::llsd_map(vec![
            ("item_id", Llsd::String(item_id.to_string())),
            ("parent_id", Llsd::String(folder_id.to_string())),
            ("asset_id", Llsd::String(asset_id.to_string())),
            ("name", Llsd::String("Shape".to_owned())),
            ("type", Llsd::Integer(13)),
            ("inv_type", Llsd::Integer(18)),
            ("flags", Llsd::Integer(0)),
        ]);
        let category = super::llsd_map(vec![
            ("category_id", Llsd::String(sub_id.to_string())),
            ("parent_id", Llsd::String(folder_id.to_string())),
            ("name", Llsd::String("Sub".to_owned())),
            ("type_default", Llsd::Integer(-1)),
            ("version", Llsd::Integer(1)),
        ]);
        let folder = super::llsd_map(vec![
            ("folder_id", Llsd::Uuid(folder_id)),
            ("version", Llsd::Integer(2)),
            ("descendents", Llsd::Integer(2)),
            ("categories", Llsd::Array(vec![category])),
            ("items", Llsd::Array(vec![item])),
        ]);
        let body = super::llsd_map(vec![("folders", Llsd::Array(vec![folder]))]);

        let events = inventory_descendents_from_llsd(&body);
        let item_ids: Vec<(Uuid, Uuid)> = events
            .iter()
            .flat_map(|event| match event {
                Event::InventoryDescendents { items, .. } => items.clone(),
                _other => Vec::new(),
            })
            .map(|item| (item.item_id.uuid(), item.asset_id))
            .collect();
        let folder_ids: Vec<Uuid> = events
            .iter()
            .flat_map(|event| match event {
                Event::InventoryDescendents { folders, .. } => folders.clone(),
                _other => Vec::new(),
            })
            .map(|folder| folder.folder_id.uuid())
            .collect();
        // The string-encoded item and sub-folder ids must survive (a strict `uuid`
        // read would nil them and the placeholder filter would drop them).
        assert_eq!(item_ids, vec![(item_id, asset_id)]);
        assert_eq!(folder_ids, vec![sub_id]);
    }

    #[test]
    fn bulk_update_inventory_round_trip() -> Result<(), sl_wire::WireError> {
        let transaction_id = Uuid::from_u128(0xf0);
        // The bulk wire form carries no folder version (parser defaults 0) and no
        // last-owner id (parser defaults nil).
        let folders = vec![InventoryFolder {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0xf1)),
            parent_id: crate::types::optional_key_from_wire(Uuid::from_u128(0xf2)),
            name: "Folder".to_owned(),
            folder_type: -1,
            version: 0,
        }];
        let mut item = sample_item(0xf3);
        item.last_owner_id = Uuid::nil();
        let items = vec![item];
        assert_eq!(
            bulk_update_inventory_from_llsd(&bulk_update_inventory_to_llsd(
                transaction_id,
                &folders,
                &items
            )?),
            Some((transaction_id, folders, items))
        );
        Ok(())
    }

    #[test]
    fn remove_inventory_objects_round_trip() {
        let folders = vec![InventoryFolderKey::from(Uuid::from_u128(0xe1))];
        let items = vec![
            InventoryKey::from(Uuid::from_u128(0xe2)),
            InventoryKey::from(Uuid::from_u128(0xe3)),
        ];
        let body = remove_inventory_objects_to_llsd(
            Uuid::from_u128(0xe4),
            Uuid::from_u128(0xe5),
            &folders,
            &items,
        );
        assert_eq!(
            remove_inventory_objects_from_llsd(&body),
            Some((folders, items))
        );
    }

    /// An event-queue `RemoveInventoryObjects` with a list left out, a nil id
    /// in the other and its ids as strings — the shapes an LLSD encoder may
    /// choose — still names the one item; a body that is not a map is refused.
    #[test]
    fn remove_inventory_objects_reads_lenient_shapes() {
        let item = Uuid::from_u128(0xe6);
        let body = llsd_map(vec![(
            "ItemData",
            Llsd::Array(vec![
                llsd_map(vec![("ItemID", Llsd::String(item.to_string()))]),
                llsd_map(vec![("ItemID", Llsd::Uuid(Uuid::nil()))]),
            ]),
        )]);
        assert_eq!(
            remove_inventory_objects_from_llsd(&body),
            Some((Vec::new(), vec![InventoryKey::from(item)]))
        );
        assert_eq!(
            remove_inventory_objects_from_llsd(&Llsd::Array(Vec::new())),
            None
        );
    }

    /// A `BulkUpdateInventory` whose `U32` fields are the big-endian binary a
    /// real grid sends — OpenSim's `LLSDxmlEncode2.AddElem(name, uint)`, and
    /// the reference's `ll_U32_from_sd` on the reading side. Read as integers
    /// these came back 0, and the full-permission copy taken out of a notecard
    /// showed up as "(no copy) (no modify) (no transfer)".
    #[test]
    fn bulk_update_inventory_reads_binary_u32_masks() {
        // Written out as the bytes on the wire rather than through the
        // encoder, so the byte order is asserted and not assumed.
        let full = 0x0009_e000_u32;
        let item = llsd_map(vec![
            ("ItemID", Llsd::Uuid(Uuid::from_u128(0xb1))),
            ("FolderID", Llsd::Uuid(Uuid::from_u128(0xb2))),
            ("AssetID", Llsd::Uuid(Uuid::from_u128(0xb3))),
            ("CreatorID", Llsd::Uuid(Uuid::from_u128(0xb4))),
            ("OwnerID", Llsd::Uuid(Uuid::from_u128(0xb5))),
            ("GroupID", Llsd::Uuid(Uuid::nil())),
            ("GroupOwned", Llsd::Boolean(false)),
            ("Name", Llsd::String("TestLandmark".to_owned())),
            ("Description", Llsd::String(String::new())),
            ("Type", Llsd::Integer(3)),
            ("InvType", Llsd::Integer(3)),
            ("SaleType", Llsd::Integer(0)),
            ("SalePrice", Llsd::Integer(0)),
            ("CreationDate", Llsd::Integer(1_788_700_000)),
            ("BaseMask", Llsd::Binary(vec![0x00, 0x09, 0xe0, 0x00])),
            ("OwnerMask", Llsd::Binary(vec![0x00, 0x09, 0xe0, 0x00])),
            ("GroupMask", Llsd::Binary(vec![0x00, 0x00, 0x00, 0x00])),
            ("EveryoneMask", Llsd::Binary(vec![0x00, 0x08, 0xa0, 0x00])),
            ("NextOwnerMask", Llsd::Binary(vec![0x00, 0x08, 0xe0, 0x07])),
            ("Flags", Llsd::Binary(vec![0x00, 0x00, 0x00, 0x01])),
            ("CallbackID", Llsd::Binary(vec![0x00, 0x00, 0x00, 0x00])),
        ]);
        let body = llsd_map(vec![
            (
                "AgentData",
                Llsd::Array(vec![llsd_map(vec![(
                    "TransactionID",
                    Llsd::Uuid(Uuid::from_u128(0xb0)),
                )])]),
            ),
            ("FolderData", Llsd::Array(Vec::new())),
            ("ItemData", Llsd::Array(vec![item])),
        ]);
        // Every mask and the flags of every item the body carried, so "no item
        // at all" fails as loudly as a zeroed one. All of these read 0 while
        // the masks were parsed as integers.
        let read: Vec<(Permissions5, u32)> = bulk_update_inventory_from_llsd(&body)
            .into_iter()
            .flat_map(|(_transaction, _folders, items)| items)
            .map(|item| (item.permissions, item.flags))
            .collect();
        assert_eq!(
            read,
            vec![(
                Permissions5 {
                    base: Permissions::from_bits(full),
                    owner: Permissions::from_bits(full),
                    group: Permissions::NONE,
                    everyone: Permissions::from_bits(0x0008_a000),
                    next_owner: Permissions::from_bits(0x0008_e007),
                },
                1
            )]
        );
    }

    /// A port is read from whatever shape the writer chose. It matters more
    /// than a wrong number would: each caller takes it with `?`, so a port that
    /// cannot be read drops the whole `TeleportFinish` / `CrossedRegion` /
    /// `EnableSimulator` — a teleport that simply never happens.
    #[test]
    fn a_port_is_read_from_every_shape_a_writer_may_send() {
        assert_eq!(llsd_port(&Llsd::Integer(9000)), Some(9000));
        // Two bytes big-endian, the natural binary form of a `U16`…
        assert_eq!(llsd_port(&Llsd::Binary(vec![0x23, 0x28])), Some(9000));
        // …and four, the form a writer that treats every number as a `uint`
        // sends.
        assert_eq!(
            llsd_port(&Llsd::Binary(vec![0x00, 0x00, 0x23, 0x28])),
            Some(9000)
        );
        assert_eq!(llsd_port(&Llsd::String("9000".to_owned())), Some(9000));
        // A port that does not fit is refused rather than truncated into a
        // plausible wrong one.
        assert_eq!(llsd_port(&Llsd::Integer(70_000)), None);
        assert_eq!(llsd_port(&Llsd::Undef), None);
    }

    /// A mask is a **bit pattern**: one with the reserved top bit set travels as
    /// a negative LLSD integer, and reading it with a range conversion threw it
    /// away — `PERM_ALL` plus the reserved bit came back as no permissions at
    /// all rather than as itself.
    #[test]
    fn a_mask_with_the_top_bit_survives_as_an_integer() {
        assert_eq!(llsd_u32(&Llsd::Integer(-1)), 0xffff_ffff);
        assert_eq!(llsd_u32(&Llsd::Integer(0x7fff_ffff)), 0x7fff_ffff);
        assert_eq!(
            llsd_u32(&Llsd::Binary(vec![0xff, 0xff, 0xff, 0xff])),
            0xffff_ffff
        );
    }

    /// The **descendents / per-item** item parser reads the same `U32` fields,
    /// and had the same defect one function over: a folder fetch and a
    /// `FetchInventory2` reply both decode through `inventory_item_from_llsd`,
    /// which read every mask and `flags` as an integer.
    ///
    /// It went unnoticed because it depends on the *writer*: the descendents
    /// bodies this grid sends carry integers, so the masks arrived intact and
    /// nothing looked wrong. Against a writer that sends the binary form — the
    /// one OpenSim uses for the event queue's `BulkUpdateInventory`, and the one
    /// this workspace's own simulator side now emits — every item fetched by
    /// folder would have arrived with no permissions and no flags.
    #[test]
    fn a_fetched_item_reads_binary_u32_masks() {
        // Bytes on the wire, as above: the byte order is asserted, not assumed.
        let item = llsd_map(vec![
            ("item_id", Llsd::Uuid(Uuid::from_u128(0xc1))),
            ("parent_id", Llsd::Uuid(Uuid::from_u128(0xc2))),
            ("asset_id", Llsd::Uuid(Uuid::from_u128(0xc3))),
            ("name", Llsd::String("TestLandmark".to_owned())),
            ("desc", Llsd::String(String::new())),
            ("type", Llsd::Integer(3)),
            ("inv_type", Llsd::Integer(3)),
            ("created_at", Llsd::Integer(1_788_700_000)),
            ("flags", Llsd::Binary(vec![0x00, 0x00, 0x00, 0x01])),
            (
                "permissions",
                llsd_map(vec![
                    ("base_mask", Llsd::Binary(vec![0x00, 0x09, 0xe0, 0x00])),
                    ("owner_mask", Llsd::Binary(vec![0x00, 0x09, 0xe0, 0x00])),
                    ("group_mask", Llsd::Binary(vec![0x00, 0x00, 0x00, 0x00])),
                    ("everyone_mask", Llsd::Binary(vec![0x00, 0x08, 0xa0, 0x00])),
                    (
                        "next_owner_mask",
                        Llsd::Binary(vec![0x00, 0x08, 0xe0, 0x07]),
                    ),
                    ("owner_id", Llsd::Uuid(Uuid::from_u128(0xc4))),
                    ("creator_id", Llsd::Uuid(Uuid::from_u128(0xc5))),
                ]),
            ),
            ("sale_info", llsd_map(vec![("sale_type", Llsd::Integer(0))])),
        ]);
        let read = inventory_item_from_llsd(&item).map(|item| (item.permissions, item.flags));
        assert_eq!(
            read,
            Some((
                Permissions5 {
                    base: Permissions::from_bits(0x0009_e000),
                    owner: Permissions::from_bits(0x0009_e000),
                    group: Permissions::NONE,
                    everyone: Permissions::from_bits(0x0008_a000),
                    next_owner: Permissions::from_bits(0x0008_e007),
                },
                1
            ))
        );
    }

    /// An AIS3 link names its target as `linked_id` and carries no `asset_id`;
    /// the target is read into the link's `asset_id`, as the reference reads it.
    #[test]
    fn an_ais_link_reads_its_target_from_linked_id() {
        let link = llsd_map(vec![
            ("item_id", Llsd::String(Uuid::from_u128(0xd1).to_string())),
            ("parent_id", Llsd::String(Uuid::from_u128(0xd2).to_string())),
            ("linked_id", Llsd::String(Uuid::from_u128(0xd3).to_string())),
            ("name", Llsd::String("Shape".to_owned())),
            ("desc", Llsd::String(String::new())),
            ("type", Llsd::Integer(24)),
            ("inv_type", Llsd::Integer(18)),
        ]);
        let read = inventory_item_from_llsd(&link).map(|item| item.asset_id);
        assert_eq!(read, Some(Uuid::from_u128(0xd3)));
    }

    #[test]
    fn ais_inventory_update_round_trip() -> Result<(), sl_wire::WireError> {
        let folders = vec![InventoryFolder {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0x1a1)),
            parent_id: crate::types::optional_key_from_wire(Uuid::from_u128(0x1a2)),
            name: "AIS Folder".to_owned(),
            folder_type: 8,
            version: 5,
        }];
        let items = vec![sample_item(0x1b1)];
        let listings: Vec<InventoryListing> = folders
            .iter()
            .cloned()
            .map(InventoryListing::unlisted)
            .collect();
        let (mut got_folders, mut got_items) =
            ais_inventory_update_from_llsd(&ais_inventory_update_to_llsd(&listings, &items)?);
        // The `_embedded` maps are uuid-keyed and unordered; sort for comparison.
        got_folders.sort_by_key(|folder| folder.folder_id.uuid());
        got_items.sort_by_key(|item| item.item_id.uuid());
        assert_eq!(got_folders, folders);
        assert_eq!(got_items, items);
        Ok(())
    }

    #[test]
    fn ais_updated_category_versions_parses_the_map() -> Result<(), Box<dyn std::error::Error>> {
        let cof = Uuid::from_u128(0xc0f);
        let other = Uuid::from_u128(0xabc);
        let xml = format!(
            "<llsd><map><key>_updated_category_versions</key><map>\
             <key>{cof}</key><integer>42</integer>\
             <key>{other}</key><integer>7</integer>\
             </map></map></llsd>"
        );
        let mut got = ais_updated_category_versions(&sl_wire::parse_llsd_xml(&xml)?);
        got.sort_by_key(|(folder, _version)| folder.uuid());
        let mut expected = vec![
            (InventoryFolderKey::from(cof), 42),
            (InventoryFolderKey::from(other), 7),
        ];
        expected.sort_by_key(|(folder, _version)| folder.uuid());
        assert_eq!(got, expected);
        // A reply without the map (e.g. a plain fetch) yields nothing to re-fetch.
        assert!(
            ais_updated_category_versions(&sl_wire::parse_llsd_xml("<llsd><map/></llsd>")?)
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn created_category_round_trips() {
        // The synchronous reply fixes version at 1.
        let folder = InventoryFolder {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(0x2a1)),
            parent_id: crate::types::optional_key_from_wire(Uuid::from_u128(0x2a2)),
            name: "New Category".to_owned(),
            folder_type: -1,
            version: 1,
        };
        assert_eq!(
            created_category_from_llsd(&created_category_to_llsd(&folder)),
            Some(folder)
        );
    }

    /// The `ExtEnvironment` PUT body round-trips: every field the client
    /// builder emits comes back out of the server parser, and fields the
    /// client did not send stay `None` (an all-absent body parses as the
    /// default update).
    #[test]
    fn environment_update_round_trips() -> Result<(), Box<dyn std::error::Error>> {
        let full = crate::types::EnvironmentUpdate {
            day_length: Some(14400),
            day_offset: Some(3600),
            track_altitudes: Some([500.0, 1500.0, 2500.0]),
            day_cycle: Some(crate::types::DayCycle {
                name: "Cycle".to_owned(),
                water_track: vec![crate::types::DayCycleFrame {
                    keyframe: 0.0,
                    name: "Water".to_owned(),
                }],
                sky_tracks: Vec::new(),
                sky_frames: std::collections::BTreeMap::new(),
                water_frames: std::collections::BTreeMap::new(),
            }),
            day_asset: Some(Uuid::from_u128(0xda)),
            day_name: Some("A Preset".to_owned()),
            flags: 3,
        };
        let body = sl_wire::parse_llsd_xml(&super::build_environment_update_request(&full))?;
        // The empty day cycle's frame maps decode as empty; the water track
        // survives, so compare piecewise where the wholesale comparison would
        // be distorted by nothing — the shapes match exactly here.
        assert_eq!(super::environment_update_from_llsd(&body), Some(full));

        let sparse = crate::types::EnvironmentUpdate {
            flags: 1,
            ..crate::types::EnvironmentUpdate::default()
        };
        let body = sl_wire::parse_llsd_xml(&super::build_environment_update_request(&sparse))?;
        assert_eq!(super::environment_update_from_llsd(&body), Some(sparse));

        // A body without the `environment` envelope is a malformed request.
        assert_eq!(
            super::environment_update_from_llsd(&sl_wire::parse_llsd_xml("<llsd><map/></llsd>")?),
            None
        );
        Ok(())
    }

    /// The event-queue forms Second Life answers a land search and a land
    /// holdings lookup with round-trip through the client's decoders, the
    /// land product included, and a row without one decodes as without one.
    #[test]
    fn event_queue_land_and_holdings_replies_round_trip() -> Result<(), String> {
        use crate::types::{DirLandResult, PlacesResult};
        use sl_types::key::ParcelKey;
        use sl_types::map::{GlobalCoordinates, RegionName};
        let agent = Uuid::from_u128(0xA);
        let query = Uuid::from_u128(0x0E);
        let land = vec![
            DirLandResult {
                parcel_id: ParcelKey::from(Uuid::from_u128(0x1)),
                name: "Linden Shore".to_owned(),
                auction: false,
                for_sale: true,
                sale_price: Some(LindenAmount(4_500)),
                actual_area: LandArea(1_024),
                product_sku: Some("023".to_owned()),
            },
            DirLandResult {
                parcel_id: ParcelKey::from(Uuid::from_u128(0x2)),
                name: "Plain".to_owned(),
                auction: false,
                for_sale: true,
                sale_price: Some(LindenAmount(10)),
                actual_area: LandArea(512),
                product_sku: None,
            },
        ];
        let body = super::dir_land_reply_to_caps_llsd(agent, query, &land)
            .map_err(|error| error.to_string())?;
        assert_eq!(
            super::dir_land_reply_from_caps_llsd(&body).map_err(|error| error.to_string())?,
            Some((query, land))
        );
        let none = super::dir_land_reply_to_caps_llsd(agent, query, &[])
            .map_err(|error| error.to_string())?;
        assert!(none.get("QueryReplies").is_none());
        assert_eq!(
            super::dir_land_reply_from_caps_llsd(&none).map_err(|error| error.to_string())?,
            Some((query, Vec::new()))
        );

        let transaction = Uuid::from_u128(0x7);
        let holdings = vec![PlacesResult {
            owner_id: agent,
            name: "Home".to_owned(),
            description: "Where the heart is".to_owned(),
            actual_area: LandArea(512),
            billable_area: LandArea(512),
            flags: 0x80,
            global_position: GlobalCoordinates::new(256_128.0, 256_064.0, 22.0),
            sim_name: Some(RegionName::try_new("Mauve").map_err(|error| error.to_string())?),
            snapshot_id: Some(TextureKey::from(Uuid::from_u128(0x5))),
            dwell: 12.5,
            price: LindenAmount(0),
            product_sku: Some("024".to_owned()),
        }];
        let body = super::places_reply_to_caps_llsd(agent, query, transaction, &holdings)
            .map_err(|error| error.to_string())?;
        assert_eq!(
            super::places_reply_from_caps_llsd(&body).map_err(|error| error.to_string())?,
            Some((query, transaction, holdings))
        );
        Ok(())
    }
}
