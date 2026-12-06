//! sl-wire's LLSD facade: the LLSD value model and codecs live in the `sl-llsd`
//! crate; this module re-exports that core and keeps the sl-wire-specific
//! capability (CAPS) request/response builders that depend on [`WireError`] and
//! the typed `sl-types` keys.
//!
//! Second Life / OpenSim deliver capability (CAPS) payloads — notably the
//! `EventQueueGet` long-poll and its `ParcelProperties` events — as LLSD-XML
//! over HTTP. The [`Llsd`] tree and the LLSD-XML codec come from `sl-llsd`; the
//! builders here assemble the request bodies and decode the wire-typed
//! responses.

use std::collections::HashMap;

use sl_types::key::{ExperienceKey, InventoryFolderKey, InventoryKey, ObjectKey};
use uuid::Uuid;

pub use sl_llsd::{
    Llsd, LlsdEncoding, LlsdError, parse_llsd_binary, parse_llsd_binary_prefix,
    parse_llsd_notation, parse_llsd_serialized, parse_llsd_xml, to_llsd_serialized,
};
pub(crate) use sl_llsd::{Scan, push_escaped};

use crate::error::WireError;
use crate::permissions::Permissions;

/// Builds the LLSD-XML body for a capability-seed request: an array of the
/// requested capability names.
#[must_use]
pub fn build_seed_request(capability_names: &[&str]) -> String {
    let mut out = String::from("<llsd><array>");
    for name in capability_names {
        out.push_str("<string>");
        push_escaped(&mut out, name);
        out.push_str("</string>");
    }
    out.push_str("</array></llsd>");
    out
}

/// Parses a capability-seed request — the inverse of [`build_seed_request`]:
/// an LLSD array of the capability names the client wants granted. Entries
/// that are not strings are skipped; a body that is not an array yields an
/// empty list. The requested order is preserved.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_seed_request(xml: &str) -> Result<Vec<String>, WireError> {
    let mut names = Vec::new();
    if let Llsd::Array(entries) = parse_llsd_xml(xml)? {
        for entry in entries {
            if let Some(name) = entry.as_str() {
                names.push(name.to_owned());
            }
        }
    }
    Ok(names)
}

/// Builds the LLSD-XML body for an `EventQueueGet` poll: `{ ack, done }`.
#[must_use]
pub fn build_event_queue_request(ack: Option<i32>, done: bool) -> String {
    let ack_xml = match ack {
        Some(id) => format!("<integer>{id}</integer>"),
        None => "<undef />".to_owned(),
    };
    let done_xml = i32::from(done);
    format!(
        "<llsd><map><key>ack</key>{ack_xml}<key>done</key><boolean>{done_xml}</boolean></map></llsd>"
    )
}

/// A parsed `EventQueueGet` long-poll request body: `{ ack, done }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventQueueRequest {
    /// The last batch id the client received (echoed from the previous
    /// response's `id`), or `None` (`<undef />`) on the first poll of a
    /// session.
    pub ack: Option<i32>,
    /// Whether the client is tearing the queue down (sent on region exit).
    pub done: bool,
}

/// Parses an `EventQueueGet` request — the inverse of
/// [`build_event_queue_request`], the server counterpart of
/// [`parse_event_queue_response`]. A missing or `<undef />` `ack` is `None`;
/// a missing `done` is `false`.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_event_queue_request(xml: &str) -> Result<EventQueueRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    let ack = root.get("ack").and_then(Llsd::as_i32);
    let done = root.get("done").and_then(Llsd::as_bool).unwrap_or(false);
    Ok(EventQueueRequest { ack, done })
}

/// Builds the LLSD-XML body for a `FetchInventoryDescendents2` request: a
/// `folders` array, one entry per folder to fetch, each requesting its
/// sub-folders and items sorted by name.
#[must_use]
pub fn build_fetch_inventory_request(owner_id: Uuid, folder_ids: &[InventoryFolderKey]) -> String {
    let mut out = String::from("<llsd><map><key>folders</key><array>");
    for folder in folder_ids {
        out.push_str("<map><key>folder_id</key><uuid>");
        out.push_str(&folder.to_string());
        out.push_str("</uuid><key>owner_id</key><uuid>");
        out.push_str(&owner_id.to_string());
        out.push_str(concat!(
            "</uuid>",
            "<key>fetch_folders</key><boolean>1</boolean>",
            "<key>fetch_items</key><boolean>1</boolean>",
            "<key>sort_order</key><integer>0</integer></map>",
        ));
    }
    out.push_str("</array></map></llsd>");
    out
}

/// One folder entry of a parsed `FetchInventoryDescendents2` /
/// `FetchLibDescendents2` request body: which folder to list, for which
/// owner, and what to include.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchInventoryFolderRequest {
    /// The folder whose descendents are requested.
    pub folder_id: InventoryFolderKey,
    /// The inventory owner the client believes the folder belongs to (the
    /// agent, or the library owner for `FetchLibDescendents2`).
    pub owner_id: Uuid,
    /// Whether sub-folders should be listed.
    pub fetch_folders: bool,
    /// Whether items should be listed.
    pub fetch_items: bool,
    /// The requested sort order (`0` = by name, `1` = by date).
    pub sort_order: i32,
}

/// Parses a `FetchInventoryDescendents2` / `FetchLibDescendents2` request —
/// the inverse of [`build_fetch_inventory_request`]: a `folders` array of
/// `{ folder_id, owner_id, fetch_folders, fetch_items, sort_order }` maps.
/// Missing scalars default leniently (nil ids, `true` fetch flags, sort `0`);
/// non-map array entries are skipped; a body without a `folders` array yields
/// an empty list.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_fetch_inventory_request(
    xml: &str,
) -> Result<Vec<FetchInventoryFolderRequest>, WireError> {
    let root = parse_llsd_xml(xml)?;
    let mut folders = Vec::new();
    let Some(entries) = root.get("folders").and_then(Llsd::as_array) else {
        return Ok(folders);
    };
    for entry in entries {
        if entry.as_map().is_none() {
            continue;
        }
        folders.push(FetchInventoryFolderRequest {
            folder_id: InventoryFolderKey::from(
                entry
                    .get("folder_id")
                    .and_then(Llsd::as_uuid)
                    .unwrap_or_else(Uuid::nil),
            ),
            owner_id: entry
                .get("owner_id")
                .and_then(Llsd::as_uuid)
                .unwrap_or_else(Uuid::nil),
            fetch_folders: entry
                .get("fetch_folders")
                .and_then(Llsd::as_bool)
                .unwrap_or(true),
            fetch_items: entry
                .get("fetch_items")
                .and_then(Llsd::as_bool)
                .unwrap_or(true),
            sort_order: entry.get("sort_order").and_then(Llsd::as_i32).unwrap_or(0),
        });
    }
    Ok(folders)
}

/// One item reference of a `FetchInventory2` / `FetchLib2` per-item fetch
/// request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchItemRef {
    /// The inventory owner the client believes holds the item (ignored by
    /// OpenSim's handler, but always sent by the reference viewer).
    pub owner_id: Uuid,
    /// The item to fetch.
    pub item_id: InventoryKey,
}

/// A parsed `FetchInventory2` / `FetchLib2` per-item fetch request body:
/// `{ agent_id, items: [ { owner_id, item_id } ] }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchInventoryItemsRequest {
    /// The requesting agent.
    pub agent_id: Uuid,
    /// The items to fetch.
    pub items: Vec<FetchItemRef>,
}

/// Builds the LLSD-XML body for a `FetchInventory2` / `FetchLib2` per-item
/// fetch: `{ agent_id, items: [ { owner_id, item_id } ] }` (the reference
/// viewer's `LLInventoryModel::fetchItemsFromServer` shape; for `FetchLib2`
/// the `owner_id` entries are the library owner).
#[must_use]
pub fn build_fetch_inventory_items_request(agent_id: Uuid, items: &[FetchItemRef]) -> String {
    let mut out =
        format!("<llsd><map><key>agent_id</key><uuid>{agent_id}</uuid><key>items</key><array>");
    for item in items {
        out.push_str("<map><key>owner_id</key><uuid>");
        out.push_str(&item.owner_id.to_string());
        out.push_str("</uuid><key>item_id</key><uuid>");
        out.push_str(&item.item_id.to_string());
        out.push_str("</uuid></map>");
    }
    out.push_str("</array></map></llsd>");
    out
}

/// Parses a `FetchInventory2` / `FetchLib2` per-item fetch request — the
/// inverse of [`build_fetch_inventory_items_request`]. Missing ids default to
/// nil (matching OpenSim's tolerance, which ignores `owner_id` entirely);
/// non-map array entries are skipped; a body without an `items` array yields
/// an empty list.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_fetch_inventory_items_request(
    xml: &str,
) -> Result<FetchInventoryItemsRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    let agent_id = root
        .get("agent_id")
        .and_then(Llsd::as_uuid)
        .unwrap_or_else(Uuid::nil);
    let mut items = Vec::new();
    if let Some(entries) = root.get("items").and_then(Llsd::as_array) {
        for entry in entries {
            if entry.as_map().is_none() {
                continue;
            }
            items.push(FetchItemRef {
                owner_id: entry
                    .get("owner_id")
                    .and_then(Llsd::as_uuid)
                    .unwrap_or_else(Uuid::nil),
                item_id: InventoryKey::from(
                    entry
                        .get("item_id")
                        .and_then(Llsd::as_uuid)
                        .unwrap_or_else(Uuid::nil),
                ),
            });
        }
    }
    Ok(FetchInventoryItemsRequest { agent_id, items })
}

/// Builds the LLSD-XML body for a `GroupMemberData` capability request: a map
/// with the `group_id` to fetch the full member roster for (no paging, so the
/// simulator returns every member).
#[must_use]
pub fn build_group_member_data_request(group_id: Uuid) -> String {
    format!("<llsd><map><key>group_id</key><uuid>{group_id}</uuid></map></llsd>")
}

/// Builds the binary bucket for a group notice (`IM_GROUP_NOTICE`) that carries
/// an inventory attachment. The bucket is the viewer's serialized LLSD stream:
/// the 15-byte `<? LLSD/XML ?>\n` header followed by an LLSD-XML map of the
/// attached `item_id` and `owner_id`. OpenSim's group module strips exactly the
/// 15-byte header before parsing the map, so the header must be present
/// verbatim. A notice without an attachment instead sends the one-byte empty
/// bucket (`[0]`).
#[must_use]
pub fn build_group_notice_bucket(item_id: InventoryKey, owner_id: Uuid) -> Vec<u8> {
    let body = format!(
        "<? LLSD/XML ?>\n<llsd><map>\
         <key>item_id</key><uuid>{item_id}</uuid>\
         <key>owner_id</key><uuid>{owner_id}</uuid>\
         </map></llsd>"
    );
    body.into_bytes()
}

/// Builds the LLSD-XML body for an `UpdateAvatarAppearance` capability request
/// (the modern Second Life server-side bake): a map carrying the Current Outfit
/// Folder version the grid should bake. The grid replies with `{ success,
/// error?, expected? }` and broadcasts the baked result over UDP
/// `AvatarAppearance`.
#[must_use]
pub fn build_update_avatar_appearance_request(cof_version: i32) -> String {
    format!("<llsd><map><key>cof_version</key><integer>{cof_version}</integer></map></llsd>")
}

/// Parses an `UpdateAvatarAppearance` capability request — the inverse of
/// [`build_update_avatar_appearance_request`], the simulator counterpart of
/// the client's server-side-bake trigger. Returns the Current Outfit Folder
/// version the client asked the grid to bake; a missing `cof_version` is `0`.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_update_avatar_appearance_request(xml: &str) -> Result<i32, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(root.get("cof_version").and_then(Llsd::as_i32).unwrap_or(0))
}

/// Builds the LLSD-XML metadata body for the first step of a
/// `NewFileAgentInventory` capability upload (the modern path that stores a new
/// asset *and* creates an inventory item). The simulator replies with an
/// `uploader` URL to which the raw asset bytes are then POSTed (see
/// [`parse_asset_upload_response`]).
///
/// The request is the client's own record of what it asked for, and stays worth
/// keeping past the POST: the completion names only the ids it minted, so the
/// item a viewer files in its inventory the moment the upload finishes is built
/// from the two together (no grid announces it — see
/// [`AssetUploadResponse::granted`]).
#[must_use]
pub fn build_new_file_agent_inventory_request(request: &NewFileAgentInventoryRequest) -> String {
    let mut out = String::from("<llsd><map>");
    out.push_str("<key>folder_id</key><uuid>");
    out.push_str(&request.folder_id.to_string());
    out.push_str("</uuid><key>asset_type</key><string>");
    push_escaped(&mut out, &request.asset_type);
    out.push_str("</string><key>inventory_type</key><string>");
    push_escaped(&mut out, &request.inventory_type);
    out.push_str("</string><key>name</key><string>");
    push_escaped(&mut out, &request.name);
    out.push_str("</string><key>description</key><string>");
    push_escaped(&mut out, &request.description);
    out.push_str("</string><key>next_owner_mask</key><integer>");
    out.push_str(&request.next_owner_mask.to_string());
    out.push_str("</integer><key>group_mask</key><integer>");
    out.push_str(&request.group_mask.to_string());
    out.push_str("</integer><key>everyone_mask</key><integer>");
    out.push_str(&request.everyone_mask.to_string());
    out.push_str("</integer><key>expected_upload_cost</key><integer>");
    out.push_str(&request.expected_upload_cost.to_string());
    out.push_str("</integer></map></llsd>");
    out
}

/// A `NewFileAgentInventory` step-1 metadata body: what the client asks the
/// grid to create, and the simulator view of the same fields. A missing field
/// falls back to the empty string / nil key / `0`, matching the lenient request
/// parsers elsewhere in this module.
///
/// The `asset_type` / `inventory_type` are LL's short type names (e.g.
/// `"texture"` / `"texture"`, `"animatn"` / `"animation"`, `"mesh"` /
/// `"mesh"`); the `*_mask` fields are the permission bitfields the client asks
/// be granted, which the grid may withhold (its answer is
/// [`AssetUploadResponse::granted`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NewFileAgentInventoryRequest {
    /// The inventory folder the created item is filed in.
    pub folder_id: InventoryFolderKey,
    /// LL's short asset-type name (e.g. `"texture"`, `"animatn"`, `"mesh"`).
    pub asset_type: String,
    /// LL's short inventory-type name (e.g. `"texture"`, `"animation"`).
    pub inventory_type: String,
    /// The created item's name.
    pub name: String,
    /// The created item's description.
    pub description: String,
    /// The permission bitfield granted to the next owner.
    pub next_owner_mask: u32,
    /// The permission bitfield granted to the group.
    pub group_mask: u32,
    /// The permission bitfield granted to everyone.
    pub everyone_mask: u32,
    /// The L$ price the client expects the upload to cost.
    pub expected_upload_cost: i32,
}

/// Parses a `NewFileAgentInventory` step-1 metadata body — the inverse of
/// [`build_new_file_agent_inventory_request`]. Lenient: a missing field takes
/// its [`Default`], mirroring [`parse_event_queue_request`].
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_new_file_agent_inventory_request(
    xml: &str,
) -> Result<NewFileAgentInventoryRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(NewFileAgentInventoryRequest {
        folder_id: InventoryFolderKey::from(caps_upload_uuid(&root, "folder_id")),
        asset_type: caps_upload_string(&root, "asset_type"),
        inventory_type: caps_upload_string(&root, "inventory_type"),
        name: caps_upload_string(&root, "name"),
        description: caps_upload_string(&root, "description"),
        next_owner_mask: caps_upload_mask(&root, "next_owner_mask"),
        group_mask: caps_upload_mask(&root, "group_mask"),
        everyone_mask: caps_upload_mask(&root, "everyone_mask"),
        expected_upload_cost: root
            .get("expected_upload_cost")
            .and_then(Llsd::as_i32)
            .unwrap_or(0),
    })
}

/// Reads an optional string map member, defaulting to the empty string.
fn caps_upload_string(root: &Llsd, key: &str) -> String {
    root.get(key)
        .and_then(Llsd::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Reads an optional UUID map member, defaulting to the nil UUID (the "absent"
/// key for the `From<Uuid>` newtypes these request parsers wrap).
fn caps_upload_uuid(root: &Llsd, key: &str) -> Uuid {
    root.get(key).and_then(Llsd::as_uuid).unwrap_or_default()
}

/// Reads a permission-mask map member as a `u32`, defaulting to `0` when it is
/// absent.
fn caps_upload_mask(root: &Llsd, key: &str) -> u32 {
    upload_mask(root, key).unwrap_or(0)
}

/// Reads an optional permission-mask / flags map member as a `u32`, or `None`
/// when the member is absent (as opposed to present and zero, which several
/// upload-completion fields distinguish).
///
/// An **integer** is read as a bit pattern rather than a range-checked value:
/// LL's masks run to `PERM_ALL` (`0x7fffffff`) and read back as themselves, and
/// one carrying the reserved top bit reads back out of its two's complement
/// rather than being discarded.
///
/// A **binary** element is read too, big-endian, because an LLSD writer chooses
/// the encoding and a `uint` is exactly the field OpenSim writes as four bytes
/// (`LLSDxmlEncode2.AddElem(name, uint)`). Assuming the integer form is what
/// zeroed every permission mask on an inventory item pushed over the event
/// queue, twice, in two different parsers; nothing about that assumption was
/// safer here.
fn upload_mask(root: &Llsd, key: &str) -> Option<u32> {
    match root.get(key)? {
        Llsd::Integer(value) => Some(value.cast_unsigned()),
        Llsd::Binary(bytes) if bytes.len() >= 4 => Some(
            bytes
                .iter()
                .take(4)
                .fold(0u32, |acc, &byte| (acc << 8) | u32::from(byte)),
        ),
        Llsd::String(text) => {
            let trimmed = text.trim().trim_start_matches("0x");
            u32::from_str_radix(trimmed, 16)
                .ok()
                .or_else(|| text.trim().parse().ok())
        }
        _other => None,
    }
}

/// Builds the LLSD-XML metadata body for the first step of an
/// `Update*AgentInventory` capability upload (replacing the asset of an
/// existing inventory item — gesture, notecard, script, or settings): a map
/// carrying the `item_id` to update. The simulator replies with an `uploader`
/// URL (see [`parse_asset_upload_response`]).
#[must_use]
pub fn build_update_item_asset_request(item_id: InventoryKey) -> String {
    format!("<llsd><map><key>item_id</key><uuid>{item_id}</uuid></map></llsd>")
}

/// Parses an `Update*AgentInventory` step-1 metadata body — the inverse of
/// [`build_update_item_asset_request`]. Returns the `item_id` whose asset is
/// being replaced, or the nil key if the field is absent.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_update_item_asset_request(xml: &str) -> Result<InventoryKey, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(InventoryKey::from(caps_upload_uuid(&root, "item_id")))
}

/// Builds the LLSD-XML metadata body for the first step of an
/// `Update*TaskInventory` capability upload (replacing the asset of an item
/// living inside an in-world object's **task inventory** — e.g. a notecard via
/// `UpdateNotecardTaskInventory`): a map carrying the holding object's `task_id`
/// and the `item_id` within it. Unlike the script-task body it carries no
/// compile `target` or `is_script_running`, matching the reference's
/// `LLBufferedAssetUploadInfo` task path for non-script assets. The simulator
/// replies with an `uploader` URL (see [`parse_asset_upload_response`]).
#[must_use]
pub fn build_update_task_item_asset_request(task_id: ObjectKey, item_id: InventoryKey) -> String {
    format!(
        "<llsd><map><key>task_id</key><uuid>{task_id}</uuid>\
         <key>item_id</key><uuid>{item_id}</uuid></map></llsd>"
    )
}

/// A parsed `Update*TaskInventory` step-1 metadata body — the holding object
/// (`task_id`) and the item within it (`item_id`) whose asset is replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UpdateTaskItemAssetRequest {
    /// The in-world object holding the task inventory.
    pub task_id: ObjectKey,
    /// The task-inventory item whose asset is replaced.
    pub item_id: InventoryKey,
}

/// Parses an `Update*TaskInventory` step-1 metadata body — the inverse of
/// [`build_update_task_item_asset_request`]. Absent fields default to the nil
/// key.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_update_task_item_asset_request(
    xml: &str,
) -> Result<UpdateTaskItemAssetRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(UpdateTaskItemAssetRequest {
        task_id: ObjectKey::from(caps_upload_uuid(&root, "task_id")),
        item_id: InventoryKey::from(caps_upload_uuid(&root, "item_id")),
    })
}

/// Builds the LLSD-XML metadata body for the first step of an `UpdateScriptAgent`
/// capability upload (replacing an **agent-inventory** script item's source and
/// compiling it): a map carrying the `item_id` and the compile `target`
/// (`"mono"`/`"lsl2"`/`"luau"`). The simulator replies with an `uploader` URL; the
/// completion reply carries the compile result (see
/// [`parse_asset_upload_response`]).
#[must_use]
pub fn build_update_script_agent_request(item_id: InventoryKey, target: &str) -> String {
    let mut out = String::from("<llsd><map><key>item_id</key><uuid>");
    out.push_str(&item_id.to_string());
    out.push_str("</uuid><key>target</key><string>");
    push_escaped(&mut out, target);
    out.push_str("</string></map></llsd>");
    out
}

/// A parsed `UpdateScriptAgent` step-1 metadata body — the agent-inventory
/// script item (`item_id`) and its compile `target` (`"mono"`/`"lsl2"`/`"luau"`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UpdateScriptAgentRequest {
    /// The agent-inventory script item whose source is replaced.
    pub item_id: InventoryKey,
    /// The compile target the client asked for.
    pub target: String,
}

/// Parses an `UpdateScriptAgent` step-1 metadata body — the inverse of
/// [`build_update_script_agent_request`].
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_update_script_agent_request(xml: &str) -> Result<UpdateScriptAgentRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(UpdateScriptAgentRequest {
        item_id: InventoryKey::from(caps_upload_uuid(&root, "item_id")),
        target: caps_upload_string(&root, "target"),
    })
}

/// Builds the LLSD-XML metadata body for the first step of an `UpdateScriptTask`
/// capability upload (replacing a **task-inventory** script's source inside an
/// in-world object and compiling it): a map carrying `task_id`, `item_id`,
/// `is_script_running`, the compile `target`, and — when the script runs under an
/// experience — the `experience` id. The completion reply carries the compile
/// result.
#[must_use]
pub fn build_update_script_task_request(
    task_id: ObjectKey,
    item_id: InventoryKey,
    is_script_running: bool,
    target: &str,
    experience: Option<ExperienceKey>,
) -> String {
    let mut out = String::from("<llsd><map><key>task_id</key><uuid>");
    out.push_str(&task_id.to_string());
    out.push_str("</uuid><key>item_id</key><uuid>");
    out.push_str(&item_id.to_string());
    out.push_str("</uuid><key>is_script_running</key><integer>");
    out.push_str(if is_script_running { "1" } else { "0" });
    out.push_str("</integer><key>target</key><string>");
    push_escaped(&mut out, target);
    out.push_str("</string>");
    if let Some(experience) = experience {
        out.push_str("<key>experience</key><uuid>");
        out.push_str(&experience.to_string());
        out.push_str("</uuid>");
    }
    out.push_str("</map></llsd>");
    out
}

/// A parsed `UpdateScriptTask` step-1 metadata body — the holding object, the
/// task-inventory script item, its requested run state, compile `target`, and
/// the optional `experience` it runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UpdateScriptTaskRequest {
    /// The in-world object holding the task inventory.
    pub task_id: ObjectKey,
    /// The task-inventory script item whose source is replaced.
    pub item_id: InventoryKey,
    /// Whether the script should be running after the update.
    pub is_script_running: bool,
    /// The compile target the client asked for.
    pub target: String,
    /// The experience the script runs under, if any.
    pub experience: Option<ExperienceKey>,
}

/// Parses an `UpdateScriptTask` step-1 metadata body — the inverse of
/// [`build_update_script_task_request`]. A missing `experience` (or a nil id)
/// is `None`.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_update_script_task_request(xml: &str) -> Result<UpdateScriptTaskRequest, WireError> {
    let root = parse_llsd_xml(xml)?;
    Ok(UpdateScriptTaskRequest {
        task_id: ObjectKey::from(caps_upload_uuid(&root, "task_id")),
        item_id: InventoryKey::from(caps_upload_uuid(&root, "item_id")),
        is_script_running: root
            .get("is_script_running")
            .and_then(Llsd::as_bool)
            .unwrap_or(false),
        target: caps_upload_string(&root, "target"),
        experience: root
            .get("experience")
            .and_then(Llsd::as_uuid)
            .filter(|id| !id.is_nil())
            .map(ExperienceKey::from),
    })
}

/// Builds the LLSD-XML metadata body for the first step of an
/// `UploadBakedTexture` capability upload (a temporary avatar bake, which
/// creates no inventory item): an empty map, as the viewer sends.
#[must_use]
pub fn build_upload_baked_texture_request() -> String {
    String::from("<llsd><map /></llsd>")
}

/// A parsed response from either step of a CAPS asset upload (the
/// `NewFileAgentInventory` / `UploadBakedTexture` / `Update*AgentInventory`
/// two-step uploader). The first POST yields a `state` of `"upload"` with an
/// [`uploader`](Self::uploader) URL; the second (the raw-bytes POST) yields a
/// `state` of `"complete"` with [`new_asset`](Self::new_asset) and, when an
/// inventory item was created/updated,
/// [`new_inventory_item`](Self::new_inventory_item). A failure yields some other
/// state and, usually, an [`error`](Self::error) message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AssetUploadResponse {
    /// The uploader state (`"upload"`, `"complete"`, or an error state).
    pub state: String,
    /// The URL to POST the raw asset bytes to (present on the first step).
    pub uploader: Option<String>,
    /// The newly stored asset's UUID (present on completion).
    pub new_asset: Option<Uuid>,
    /// The created/updated inventory item's UUID (present on completion when the
    /// upload produced an inventory item; nil/absent for a baked texture).
    pub new_inventory_item: Option<Uuid>,
    /// The grid's error message, if the response reported a failure.
    pub error: Option<String>,
    /// The simulator's script-compile result (`compiled`), for a script upload
    /// (`UpdateScriptAgent`/`UpdateScriptTask`). `None` for a non-script upload,
    /// which carries no `compiled` field.
    pub compiled: Option<bool>,
    /// The compiler diagnostics (`errors`) from a script upload, verbatim strings
    /// as the grid formatted them. Empty for a non-script upload or a clean
    /// compile.
    pub errors: Vec<String>,
    /// The permissions the grid actually **granted** the created item
    /// (`new_next_owner_mask` / `new_group_mask` / `new_everyone_mask`), or
    /// `None` when the completion named none — the grid is free to withhold
    /// what the request asked for, so a client that assumes it got what it
    /// asked for shows the wrong permissions on a fresh upload.
    pub granted: Option<UploadGrantedPermissions>,
    /// The created item's inventory flags (`inventory_flags`), or `None` when
    /// the completion carried none.
    pub inventory_flags: Option<u32>,
}

/// The permission masks a `NewFileAgentInventory` completion reports for the
/// item it created. The three travel together: the reference viewer takes all
/// of them if `new_next_owner_mask` is present and none of them otherwise
/// (`LLResourceUploadInfo::finishUpload`), so they are one optional value
/// rather than three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UploadGrantedPermissions {
    /// What the next owner will receive (`new_next_owner_mask`).
    pub next_owner: Permissions,
    /// What the item's group receives (`new_group_mask`).
    pub group: Permissions,
    /// What everyone receives (`new_everyone_mask`).
    pub everyone: Permissions,
}

/// Parses a CAPS asset-upload response (either step of the two-step uploader)
/// into its [`state`](AssetUploadResponse::state), `uploader` URL, and
/// `new_asset` / `new_inventory_item` ids.
///
/// A nil `new_inventory_item` (as `UploadBakedTexture` returns) is normalised to
/// `None`.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_asset_upload_response(xml: &str) -> Result<AssetUploadResponse, WireError> {
    let root = parse_llsd_xml(xml)?;
    let state = root
        .get("state")
        .and_then(Llsd::as_str)
        .unwrap_or_default()
        .to_owned();
    let uploader = root
        .get("uploader")
        .and_then(Llsd::as_str)
        .filter(|url| !url.is_empty())
        .map(str::to_owned);
    let new_asset = upload_uuid(&root, "new_asset");
    let new_inventory_item = upload_uuid(&root, "new_inventory_item").filter(|id| !id.is_nil());
    // A refusal carries its words under `error` (a text, or a map with a
    // `message`); Second Life's thumbnail uploader states them as a bare
    // `message` beside the state instead.
    let error = root
        .get("error")
        .and_then(upload_error_message)
        .or_else(|| {
            root.get("message")
                .and_then(Llsd::as_str)
                .map(str::to_owned)
        })
        .filter(|message| !message.is_empty());
    // Script uploads (`UpdateScriptAgent`/`UpdateScriptTask`) additionally report
    // the simulator's compile result: a `compiled` boolean and an `errors` array
    // of diagnostic strings. Absent for a non-script upload.
    let compiled = root.get("compiled").and_then(Llsd::as_bool);
    let errors = root
        .get("errors")
        .and_then(Llsd::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(Llsd::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    // The creation permissions and flags of a `NewFileAgentInventory`
    // completion. Gated on `new_next_owner_mask` exactly as the reference is:
    // a grid that names none of them leaves the client to assume a default,
    // and one that names the next-owner mask names all three.
    let granted = root
        .get("new_next_owner_mask")
        .map(|_| UploadGrantedPermissions {
            next_owner: Permissions::from_bits(caps_upload_mask(&root, "new_next_owner_mask")),
            group: Permissions::from_bits(caps_upload_mask(&root, "new_group_mask")),
            everyone: Permissions::from_bits(caps_upload_mask(&root, "new_everyone_mask")),
        });
    // The reference reads `inventory_flags`; OpenSim's completion carries the
    // same number under `inventory_item_flags`
    // (`OpenSim/Capabilities/LLSDAssetUploadComplete.cs`) and is therefore
    // never read by a stock viewer. Accept both — the flags are the item's, not
    // the grid's, and a spelling is not worth losing them over.
    let inventory_flags = upload_mask(&root, "inventory_flags")
        .or_else(|| upload_mask(&root, "inventory_item_flags"));
    Ok(AssetUploadResponse {
        state,
        uploader,
        new_asset,
        new_inventory_item,
        error,
        compiled,
        errors,
        granted,
        inventory_flags,
    })
}

/// Extracts a UUID-valued field from an upload response, accepting it as either
/// an LLSD `uuid` or a `string` (the viewer encodes `new_asset` as a string).
fn upload_uuid(root: &Llsd, key: &str) -> Option<Uuid> {
    let value = root.get(key)?;
    value.as_uuid().or_else(|| {
        value
            .as_str()
            .and_then(|text| Uuid::parse_str(text.trim()).ok())
    })
}

/// Extracts a human-readable message from an upload response's `error` field,
/// which may be a plain string or a map carrying a `message` key.
fn upload_error_message(error: &Llsd) -> Option<String> {
    if let Some(text) = error.as_str() {
        return Some(text.to_owned());
    }
    error
        .get("message")
        .and_then(Llsd::as_str)
        .map(str::to_owned)
}

/// Builds a CAPS asset-upload response body (either step of the two-step
/// uploader) — the inverse of [`parse_asset_upload_response`], the server
/// counterpart of the uploader-driving client. `state` is always emitted;
/// `uploader`, `new_asset`, `new_inventory_item`, `error`, and `compiled` only
/// when present, and `errors` only when non-empty — so a minimal
/// `{ state: "upload", uploader }` first-step reply and a bare
/// `{ state: "complete" }` second-step reply serialize without spurious
/// members. Built on [`Llsd::to_llsd_xml`], so it round-trips: re-parsing the
/// output yields an equal [`AssetUploadResponse`].
#[must_use]
pub fn build_asset_upload_response(response: &AssetUploadResponse) -> String {
    let mut map = HashMap::from([("state".to_owned(), Llsd::String(response.state.clone()))]);
    if let Some(uploader) = &response.uploader {
        map.insert("uploader".to_owned(), Llsd::String(uploader.clone()));
    }
    if let Some(new_asset) = response.new_asset {
        map.insert("new_asset".to_owned(), Llsd::Uuid(new_asset));
    }
    if let Some(new_inventory_item) = response.new_inventory_item {
        map.insert(
            "new_inventory_item".to_owned(),
            Llsd::Uuid(new_inventory_item),
        );
    }
    if let Some(error) = &response.error {
        map.insert("error".to_owned(), Llsd::String(error.clone()));
    }
    if let Some(compiled) = response.compiled {
        map.insert("compiled".to_owned(), Llsd::Boolean(compiled));
    }
    if !response.errors.is_empty() {
        map.insert(
            "errors".to_owned(),
            Llsd::Array(
                response
                    .errors
                    .iter()
                    .map(|message| Llsd::String(message.clone()))
                    .collect(),
            ),
        );
    }
    if let Some(granted) = response.granted {
        // All three or none: the client reads them as one value, keyed on the
        // presence of the next-owner mask.
        for (key, mask) in [
            ("new_next_owner_mask", granted.next_owner),
            ("new_group_mask", granted.group),
            ("new_everyone_mask", granted.everyone),
        ] {
            map.insert(key.to_owned(), upload_mask_llsd(mask.bits()));
        }
    }
    if let Some(flags) = response.inventory_flags {
        // The reference viewer's spelling, so what this builds is what a stock
        // viewer reads (the parser also accepts OpenSim's `inventory_item_flags`).
        map.insert("inventory_flags".to_owned(), upload_mask_llsd(flags));
    }
    Llsd::Map(map).to_llsd_xml()
}

/// Encodes a permission mask / flags word as the LLSD `integer` the wire
/// carries it in. LL's masks run to `PERM_ALL` (`0x7fffffff`) and encode as
/// themselves; the reserved top bit (`PERM_RESERVED`) has no positive `i32`, so
/// it rides as its two's-complement encoding — which is what a C# `int` field
/// serializes to and what [`upload_mask`] reads back.
const fn upload_mask_llsd(mask: u32) -> Llsd {
    Llsd::Integer(mask.cast_signed())
}

/// Media-permission bit: no one (a `perms_interact` / `perms_control` value).
pub const MEDIA_PERM_NONE: u8 = 0;
/// Media-permission bit: the object owner.
pub const MEDIA_PERM_OWNER: u8 = 1;
/// Media-permission bit: the object's group.
pub const MEDIA_PERM_GROUP: u8 = 2;
/// Media-permission bit: anyone.
pub const MEDIA_PERM_ANYONE: u8 = 4;
/// All media permissions (owner | group | anyone) — the viewer's default.
pub const MEDIA_PERM_ALL: u8 = 7;

/// Per-face media settings for the media-on-a-prim system, as carried by the
/// `ObjectMedia` / `ObjectMediaNavigate` capabilities. Mirrors the viewer's
/// `LLMediaEntry`: a prim that has media enabled carries one of these per media
/// face (faces without media are absent / `None` in the per-face list).
///
/// The field defaults match the viewer's `LLMediaEntry` constructor, so a
/// [`Default`]ed entry with [`home_url`](Self::home_url) /
/// [`current_url`](Self::current_url) set is a valid "media here" record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the viewer's LLMediaEntry: these are independent on/off media flags, not a state enum"
)]
pub struct MediaEntry {
    /// Whether the alternate (non-interactive) image is shown until the media is
    /// interacted with (`alt_image_enable`).
    pub alt_image_enable: bool,
    /// The control style: `0` = standard browser controls, `1` = mini
    /// (`controls`).
    pub controls: i32,
    /// The URL currently shown (`current_url`); a navigation changes this. The
    /// empty wire value (no media loaded) decodes to [`None`].
    pub current_url: Option<url::Url>,
    /// The home URL loaded when the media (re)starts (`home_url`). The empty wire
    /// value (no home URL) decodes to [`None`].
    pub home_url: Option<url::Url>,
    /// Whether playback loops (`auto_loop`).
    pub auto_loop: bool,
    /// Whether the media plays automatically (`auto_play`).
    pub auto_play: bool,
    /// Whether the media is scaled to fit the face (`auto_scale`).
    pub auto_scale: bool,
    /// Whether the camera zooms to the media on click (`auto_zoom`).
    pub auto_zoom: bool,
    /// Whether the first click interacts rather than zooming/selecting
    /// (`first_click_interact`).
    pub first_click_interact: bool,
    /// The media surface width in pixels (`width_pixels`).
    pub width_pixels: i32,
    /// The media surface height in pixels (`height_pixels`).
    pub height_pixels: i32,
    /// Whether the navigation white-list is enforced (`whitelist_enable`).
    pub whitelist_enable: bool,
    /// The navigation white-list URL patterns (`whitelist`).
    pub whitelist: Vec<String>,
    /// Who may interact with the media (`perms_interact`; a media-perms bitfield
    /// of [`MEDIA_PERM_OWNER`] / [`MEDIA_PERM_GROUP`] / [`MEDIA_PERM_ANYONE`]).
    pub perms_interact: u8,
    /// Who may use the media controls (`perms_control`; same bitfield).
    pub perms_control: u8,
}

impl Default for MediaEntry {
    fn default() -> Self {
        Self {
            alt_image_enable: false,
            controls: 0,
            current_url: None,
            home_url: None,
            auto_loop: false,
            auto_play: false,
            auto_scale: false,
            auto_zoom: false,
            first_click_interact: false,
            width_pixels: 0,
            height_pixels: 0,
            whitelist_enable: false,
            whitelist: Vec::new(),
            perms_interact: MEDIA_PERM_ALL,
            perms_control: MEDIA_PERM_ALL,
        }
    }
}

impl MediaEntry {
    /// Decodes a [`MediaEntry`] from its LLSD map form (one per-face entry of an
    /// `ObjectMedia` response's `object_media_data` array). Missing fields fall
    /// back to the viewer's [`Default`] values.
    ///
    /// An address that is no URL reads as [`None`], with a warning: both grids
    /// keep whatever text an `ObjectMediaNavigate` hands them (Second Life as
    /// `https://not a url`, OpenSim as `not a url`), anybody who may interact
    /// with the face may send one, and refusing the record would cost the
    /// viewer the media of every face of the object (`book/src/gridspec/
    /// media.md`).
    ///
    /// # Errors
    /// Returns [`WireError::Llsd`] if a present field is of the wrong
    /// LLSD kind.
    pub fn from_llsd(value: &Llsd) -> Result<Self, WireError> {
        let default = Self::default();
        Ok(Self {
            alt_image_enable: llsd_bool(value, "alt_image_enable", default.alt_image_enable)?,
            controls: llsd_int(value, "controls", default.controls)?,
            current_url: llsd_media_url(value, "current_url")?,
            home_url: llsd_media_url(value, "home_url")?,
            auto_loop: llsd_bool(value, "auto_loop", default.auto_loop)?,
            auto_play: llsd_bool(value, "auto_play", default.auto_play)?,
            auto_scale: llsd_bool(value, "auto_scale", default.auto_scale)?,
            auto_zoom: llsd_bool(value, "auto_zoom", default.auto_zoom)?,
            first_click_interact: llsd_bool(
                value,
                "first_click_interact",
                default.first_click_interact,
            )?,
            width_pixels: llsd_int(value, "width_pixels", default.width_pixels)?,
            height_pixels: llsd_int(value, "height_pixels", default.height_pixels)?,
            whitelist_enable: llsd_bool(value, "whitelist_enable", default.whitelist_enable)?,
            whitelist: value
                .field_array("whitelist", "whitelist")?
                .map(|array| {
                    array
                        .iter()
                        .filter_map(|entry| entry.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            perms_interact: llsd_perm(value, "perms_interact", default.perms_interact)?,
            perms_control: llsd_perm(value, "perms_control", default.perms_control)?,
        })
    }

    /// Serializes this entry as the LLSD-XML `<map>…</map>` body the viewer
    /// sends for one face of an `ObjectMedia` UPDATE (the field order matches
    /// the viewer's `LLMediaEntry::asLLSD`).
    fn push_llsd_map(&self, out: &mut String) {
        out.push_str("<map>");
        push_bool_field(out, "alt_image_enable", self.alt_image_enable);
        push_int_field(out, "controls", self.controls);
        push_string_field(
            out,
            "current_url",
            &crate::optional_url_to_wire(self.current_url.as_ref()),
        );
        push_string_field(
            out,
            "home_url",
            &crate::optional_url_to_wire(self.home_url.as_ref()),
        );
        push_bool_field(out, "auto_loop", self.auto_loop);
        push_bool_field(out, "auto_play", self.auto_play);
        push_bool_field(out, "auto_scale", self.auto_scale);
        push_bool_field(out, "auto_zoom", self.auto_zoom);
        push_bool_field(out, "first_click_interact", self.first_click_interact);
        push_int_field(out, "width_pixels", self.width_pixels);
        push_int_field(out, "height_pixels", self.height_pixels);
        push_bool_field(out, "whitelist_enable", self.whitelist_enable);
        out.push_str("<key>whitelist</key><array>");
        for pattern in &self.whitelist {
            out.push_str("<string>");
            push_escaped(out, pattern);
            out.push_str("</string>");
        }
        out.push_str("</array>");
        push_int_field(out, "perms_interact", i32::from(self.perms_interact));
        push_int_field(out, "perms_control", i32::from(self.perms_control));
        out.push_str("</map>");
    }

    /// Whether `url` may be navigated to under this entry's white-list: `true`
    /// when the white-list is disabled, empty, or matched. Mirrors the
    /// viewer's `LLMediaEntry::checkCandidateUrl` — a viewer must bounce a
    /// navigation whose target fails this check back to the current (or home)
    /// URL.
    #[must_use]
    pub fn check_candidate_url(&self, url: &url::Url) -> bool {
        if self.whitelist_enable {
            Self::url_passes_whitelist(url, &self.whitelist)
        } else {
            true
        }
    }

    /// Whether `url` matches `whitelist` (an **empty** list passes
    /// everything, matching the viewer's `checkUrlAgainstWhitelist`). Each
    /// entry is split into scheme / authority / path parts, each a
    /// case-insensitive glob pattern where `*` matches any run of characters
    /// and an absent part matches anything (a scheme-less entry like
    /// `example.com` matches that host under any scheme; a path-less entry
    /// matches every path).
    #[must_use]
    pub fn url_passes_whitelist(url: &url::Url, whitelist: &[String]) -> bool {
        if whitelist.is_empty() {
            return true;
        }
        whitelist
            .iter()
            .any(|filter| whitelist_entry_matches(url, filter))
    }
}

/// Whether one white-list entry matches `url` (see
/// [`MediaEntry::url_passes_whitelist`]).
fn whitelist_entry_matches(url: &url::Url, filter: &str) -> bool {
    let (scheme_pattern, rest) = match filter.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        None => ("", filter),
    };
    let (authority_pattern, path_pattern) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    glob_match(url.scheme(), scheme_pattern)
        && glob_match(url.authority(), authority_pattern)
        && glob_match(url.path(), path_pattern)
}

/// Case-insensitive full-string glob match where `*` matches any run of
/// characters and the **empty pattern matches everything** (the viewer's
/// `pattern_match` semantics for white-list URL parts).
fn glob_match(candidate: &str, pattern: &str) -> bool {
    if pattern.is_empty() {
        return true;
    }
    let candidate = candidate.to_lowercase();
    let pattern = pattern.to_lowercase();
    let mut parts = pattern.split('*');
    let Some(first) = parts.next() else {
        return candidate.is_empty();
    };
    let Some(after_prefix) = candidate.strip_prefix(first) else {
        return false;
    };
    let middle_and_last: Vec<&str> = parts.collect();
    let Some((last, middles)) = middle_and_last.split_last() else {
        // No `*` at all: the pattern must equal the candidate.
        return after_prefix.is_empty();
    };
    let mut remaining = after_prefix;
    for middle in middles {
        let Some(found) = remaining.find(middle) else {
            return false;
        };
        let after = found.saturating_add(middle.len());
        remaining = remaining.get(after..).unwrap_or("");
    }
    remaining.ends_with(last)
}

/// Reads a boolean LLSD map field, falling back to `default` when absent. A
/// present key of the wrong LLSD kind is rejected (see [`Llsd::field_bool`]).
fn llsd_bool(value: &Llsd, key: &'static str, default: bool) -> Result<bool, WireError> {
    Ok(value.field_bool(key, key)?.unwrap_or(default))
}

/// Reads an integer LLSD map field, falling back to `default` when absent. A
/// present key of the wrong LLSD kind is rejected (see [`Llsd::field_i32`]).
fn llsd_int(value: &Llsd, key: &'static str, default: i32) -> Result<i32, WireError> {
    Ok(value.field_i32(key, key)?.unwrap_or(default))
}

/// Reads a string LLSD map field, defaulting to the empty string when absent. A
/// present key of the wrong LLSD kind is rejected (see [`Llsd::field_str`]).
fn llsd_string(value: &Llsd, key: &'static str) -> Result<String, WireError> {
    Ok(value.field_str(key, key)?.unwrap_or_default().to_owned())
}

/// Reads an address field of a media entry: empty or absent is [`None`], and
/// so — with a warning — is text that is no URL (see
/// [`MediaEntry::from_llsd`]). A present key of the wrong LLSD kind is
/// rejected.
fn llsd_media_url(value: &Llsd, key: &'static str) -> Result<Option<url::Url>, WireError> {
    let raw = llsd_string(value, key)?;
    Ok(
        crate::optional_url_from_wire(key, &raw).unwrap_or_else(|error| {
            tracing::warn!(
                field = key,
                %error,
                "a media entry's address is no URL; reading the face as having none"
            );
            None
        }),
    )
}

/// Reads a media-permission byte field, falling back to `default` when absent or
/// out of a byte's range. A present key of the wrong LLSD kind (not an integer)
/// is rejected (see [`Llsd::field_i32`]).
fn llsd_perm(value: &Llsd, key: &'static str, default: u8) -> Result<u8, WireError> {
    Ok(value
        .field_i32(key, key)?
        .and_then(|raw| u8::try_from(raw).ok())
        .unwrap_or(default))
}

/// Reads a UUID-valued LLSD value, accepting either a `uuid` or a `string`.
fn llsd_uuid(value: &Llsd) -> Option<Uuid> {
    value.as_uuid().or_else(|| {
        value
            .as_str()
            .and_then(|text| Uuid::parse_str(text.trim()).ok())
    })
}

/// Appends `<key>{key}</key><boolean>{0|1}</boolean>` to `out`.
fn push_bool_field(out: &mut String, key: &str, value: bool) {
    out.push_str("<key>");
    out.push_str(key);
    out.push_str("</key><boolean>");
    out.push(if value { '1' } else { '0' });
    out.push_str("</boolean>");
}

/// Appends `<key>{key}</key><integer>{value}</integer>` to `out`.
fn push_int_field(out: &mut String, key: &str, value: i32) {
    out.push_str("<key>");
    out.push_str(key);
    out.push_str("</key><integer>");
    out.push_str(&value.to_string());
    out.push_str("</integer>");
}

/// Appends `<key>{key}</key><string>{escaped value}</string>` to `out`.
fn push_string_field(out: &mut String, key: &str, value: &str) {
    out.push_str("<key>");
    out.push_str(key);
    out.push_str("</key><string>");
    push_escaped(out, value);
    out.push_str("</string>");
}

/// Builds the LLSD-XML body for an `ObjectMedia` capability **GET** request: a
/// `{ verb: "GET", object_id }` map asking for an object's current per-face
/// media. The simulator replies with an [`ObjectMediaResponse`].
#[must_use]
pub fn build_object_media_get_request(object_id: ObjectKey) -> String {
    let object_id = object_id.uuid();
    format!(
        "<llsd><map><key>verb</key><string>GET</string><key>object_id</key><uuid>{object_id}</uuid></map></llsd>"
    )
}

/// Builds the LLSD-XML body for an `ObjectMedia` capability **UPDATE** request:
/// a `{ verb: "UPDATE", object_id, object_media_data: [...] }` map that sets the
/// object's per-face media. `faces` is one entry per prim face in order; a face
/// with no media is `None` (serialized as an LLSD `undef`, as the viewer does).
#[must_use]
pub fn build_object_media_update_request(
    object_id: ObjectKey,
    faces: &[Option<MediaEntry>],
) -> String {
    let mut out =
        String::from("<llsd><map><key>verb</key><string>UPDATE</string><key>object_id</key><uuid>");
    out.push_str(&object_id.uuid().to_string());
    out.push_str("</uuid><key>object_media_data</key><array>");
    for face in faces {
        match face {
            Some(entry) => entry.push_llsd_map(&mut out),
            None => out.push_str("<undef />"),
        }
    }
    out.push_str("</array></map></llsd>");
    out
}

/// Builds the LLSD-XML body for an `ObjectMediaNavigate` capability request: a
/// `{ object_id, current_url, texture_index }` map navigating the media on a
/// single face (`face`) to `url`.
#[must_use]
pub fn build_object_media_navigate_request(object_id: ObjectKey, face: u8, url: &str) -> String {
    let mut out = String::from("<llsd><map><key>object_id</key><uuid>");
    out.push_str(&object_id.uuid().to_string());
    out.push_str("</uuid><key>current_url</key><string>");
    push_escaped(&mut out, url);
    out.push_str("</string><key>texture_index</key><integer>");
    out.push_str(&u32::from(face).to_string());
    out.push_str("</integer></map></llsd>");
    out
}

/// A decoded `ObjectMedia` capability GET response: the object's per-face media
/// (one slot per prim face, `None` for a face without media) and the media
/// version string the simulator advances on every media change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ObjectMediaResponse {
    /// The object the media belongs to.
    pub object_id: ObjectKey,
    /// The media version string (`x-mv:<serial>/<uuid>`); the same value the
    /// object's `MediaURL` field carries, advanced on every media change.
    pub version: String,
    /// Per-face media, one slot per prim face in order; `None` for a face that
    /// has no media.
    pub faces: Vec<Option<MediaEntry>>,
}

impl ObjectMediaResponse {
    /// Decodes an [`ObjectMediaResponse`] from the LLSD body of an `ObjectMedia`
    /// GET reply (`{ object_id, object_media_version, object_media_data }`).
    ///
    /// `object_id` is the identity the reply is *about* and is mandatory: the
    /// simulator always populates it (OpenSim `MoapModule.cs` `resp.PrimID =
    /// primId`), and the viewer keys the reply on it — Firestorm
    /// (`llmediadataclient.cpp:953-959`) drops the entire response when the id
    /// does not match the requested object, so an absent (null) id is a
    /// malformed reply, not a legitimate empty result. `object_media_version`
    /// and `object_media_data` are read without a presence check (absent →
    /// empty), matching the viewer, which reads them unconditionally
    /// (`llmediadataclient.cpp:962-963`).
    ///
    /// # Errors
    /// Returns [`WireError::Llsd`] wrapping [`LlsdError::MissingField`] if
    /// `object_id` is absent, and [`LlsdError::MalformedField`] if `object_id`
    /// (or any present field) is of the wrong LLSD kind.
    pub fn from_llsd(body: &Llsd) -> Result<Self, WireError> {
        let object_id =
            match body.get("object_id") {
                None => {
                    return Err(LlsdError::MissingField {
                        field: "object_id".into(),
                    }
                    .into());
                }
                Some(value) => llsd_uuid(value).map(ObjectKey::from).ok_or_else(|| {
                    LlsdError::MalformedField {
                        field: "object_id".into(),
                        value: value.kind().to_owned(),
                    }
                })?,
            };
        let version = body
            .field_str("object_media_version", "object_media_version")?
            .unwrap_or_default()
            .to_owned();
        let faces = match body.field_array("object_media_data", "object_media_data")? {
            None => Vec::new(),
            Some(array) => array
                .iter()
                .map(|entry| match entry {
                    Llsd::Map(_) => MediaEntry::from_llsd(entry).map(Some),
                    _ => Ok(None),
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        Ok(Self {
            object_id,
            version,
            faces,
        })
    }

    /// Serializes an [`ObjectMediaResponse`] as an `ObjectMedia` GET reply body
    /// (`{ object_id, object_media_version, object_media_data }`) — the inverse
    /// of [`ObjectMediaResponse::from_llsd`], the simulator counterpart of the
    /// media-fetching client. Round-trips: parsing the output back through
    /// [`from_llsd`](Self::from_llsd) yields an equal value.
    #[must_use]
    pub fn to_llsd(&self) -> String {
        let mut out = String::from("<llsd><map><key>object_id</key><uuid>");
        out.push_str(&self.object_id.uuid().to_string());
        out.push_str("</uuid><key>object_media_version</key><string>");
        push_escaped(&mut out, &self.version);
        out.push_str("</string><key>object_media_data</key><array>");
        for face in &self.faces {
            match face {
                Some(entry) => entry.push_llsd_map(&mut out),
                None => out.push_str("<undef />"),
            }
        }
        out.push_str("</array></map></llsd>");
        out
    }
}

/// A parsed `ObjectMedia` capability request, routed on the body's `verb`
/// member — the simulator side of [`build_object_media_get_request`] /
/// [`build_object_media_update_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ObjectMediaRequest {
    /// `verb: "GET"` — fetch the object's current per-face media.
    Get {
        /// The object whose media is fetched.
        object_id: ObjectKey,
    },
    /// `verb: "UPDATE"` — set the object's per-face media.
    Update {
        /// The object whose media is set.
        object_id: ObjectKey,
        /// The new per-face media (one slot per prim face; `None` for a face
        /// without media).
        faces: Vec<Option<MediaEntry>>,
    },
}

/// Parses an `ObjectMedia` capability request from its already-decoded LLSD
/// body — the inverse of the `build_object_media_{get,update}_request` pair.
/// Routes on the `verb` member.
///
/// # Errors
///
/// Returns a [`WireError`] for an absent or non-string `verb`, an absent or
/// unparsable `object_id`, or a `verb` other than `"GET"` / `"UPDATE"` — each
/// of which the handler answers `400` to, now able to say which one it was.
pub fn parse_object_media_request(body: &Llsd) -> Result<ObjectMediaRequest, WireError> {
    let verb = body.require_str("verb", "verb")?.to_owned();
    let object_id = ObjectKey::from(body.require_uuid("object_id", "object_id")?);
    match verb.as_str() {
        "GET" => Ok(ObjectMediaRequest::Get { object_id }),
        "UPDATE" => Ok(ObjectMediaRequest::Update {
            object_id,
            faces: object_media_faces(body),
        }),
        _other => Err(WireError::InvalidScalar {
            field: "verb".into(),
            value: verb,
        }),
    }
}

/// Reads the `object_media_data` per-face array leniently: a map entry decodes
/// to `Some(MediaEntry)` (a malformed one to `None`), any other entry to
/// `None`, mirroring [`ObjectMediaResponse::from_llsd`].
fn object_media_faces(body: &Llsd) -> Vec<Option<MediaEntry>> {
    body.get("object_media_data")
        .and_then(Llsd::as_array)
        .map(|array| {
            array
                .iter()
                .map(|entry| match entry {
                    Llsd::Map(_) => MediaEntry::from_llsd(entry).ok(),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A parsed `ObjectMediaNavigate` capability request — the object, the prim
/// face (`texture_index`), and the URL the client is navigating that face to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ObjectMediaNavigateRequest {
    /// The object whose media face is navigated.
    pub object_id: ObjectKey,
    /// The prim face (`texture_index`) being navigated.
    pub face: u8,
    /// The URL the face is navigated to (`current_url`).
    pub url: String,
}

/// Parses an `ObjectMediaNavigate` request from its already-decoded LLSD body —
/// the inverse of [`build_object_media_navigate_request`]. An absent
/// `current_url` is an empty one: navigating a face to nothing is how the
/// reference clears it.
///
/// # Errors
///
/// Returns a [`WireError`] for an absent or unparsable `object_id`, or a
/// `texture_index` that is absent or outside the prim-face range.
pub fn parse_object_media_navigate_request(
    body: &Llsd,
) -> Result<ObjectMediaNavigateRequest, WireError> {
    let object_id = ObjectKey::from(body.require_uuid("object_id", "object_id")?);
    let raw_face = body.require_i32("texture_index", "texture_index")?;
    let face = u8::try_from(raw_face).map_err(|_error| WireError::ValueOutOfRange {
        field: "texture_index".into(),
        value: i64::from(raw_face),
    })?;
    let url = body
        .field_str("current_url", "current_url")?
        .unwrap_or_default()
        .to_owned();
    Ok(ObjectMediaNavigateRequest {
        object_id,
        face,
        url,
    })
}

/// A single event from an [`EventQueueResponse`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EventQueueEvent {
    /// The event message name (e.g. `"ParcelProperties"`).
    pub message: String,
    /// The event body (an LLSD value, usually a map).
    pub body: Llsd,
}

/// A parsed `EventQueueGet` response.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EventQueueResponse {
    /// The response id, echoed back as the next request's `ack`.
    pub id: i32,
    /// The events delivered in this response.
    pub events: Vec<EventQueueEvent>,
}

/// Parses a capability-seed response: an LLSD map of capability name to URL.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_seed_response(xml: &str) -> Result<HashMap<String, String>, WireError> {
    let mut capabilities = HashMap::new();
    if let Llsd::Map(map) = parse_llsd_xml(xml)? {
        for (name, value) in map {
            if let Some(url) = value.as_str() {
                capabilities.insert(name, url.to_owned());
            }
        }
    }
    Ok(capabilities)
}

/// Builds a capability-seed grant response — the inverse of
/// [`parse_seed_response`], the server counterpart of the client's
/// [`build_seed_request`]: an LLSD map of granted capability name to URL.
/// Built on [`Llsd::to_llsd_xml`], whose sorted map keys make the output
/// deterministic — equal grants serialize byte-identically, so a retried
/// seed POST can be answered with an identical body.
#[must_use]
pub fn build_seed_response(capabilities: &HashMap<String, String>) -> String {
    let map = capabilities
        .iter()
        .map(|(name, url)| (name.clone(), Llsd::String(url.clone())))
        .collect();
    Llsd::Map(map).to_llsd_xml()
}

/// Parses an `EventQueueGet` response into its id and events.
///
/// # Errors
///
/// Returns [`WireError::Xml`] if the body is not well-formed XML.
pub fn parse_event_queue_response(xml: &str) -> Result<EventQueueResponse, WireError> {
    let root = parse_llsd_xml(xml)?;
    let id = root.get("id").and_then(Llsd::as_i32).unwrap_or(0);
    let mut events = Vec::new();
    if let Some(array) = root.get("events").and_then(Llsd::as_array) {
        for event in array {
            let message = event
                .get("message")
                .and_then(Llsd::as_str)
                .unwrap_or("")
                .to_owned();
            if message.is_empty() {
                continue;
            }
            let body = event.get("body").cloned().unwrap_or(Llsd::Undef);
            events.push(EventQueueEvent { message, body });
        }
    }
    Ok(EventQueueResponse { id, events })
}

/// Builds an `EventQueueGet` response body: a `{ id, events: [{ message, body
/// }…] }` batch. The inverse of [`parse_event_queue_response`] (and the server
/// counterpart of the client's [`build_event_queue_request`]) — a simulator's
/// CAPS event queue serializes the events it has buffered for the next long-poll
/// reply, tagging the batch with the `id` the client echoes back as its next
/// `ack`. Built on [`Llsd::to_llsd_xml`], so it round-trips: re-parsing the
/// output yields an equal [`EventQueueResponse`].
#[must_use]
pub fn build_event_queue_response(id: i32, events: &[EventQueueEvent]) -> String {
    let event_array = events
        .iter()
        .map(|event| {
            Llsd::Map(HashMap::from([
                ("message".to_owned(), Llsd::String(event.message.clone())),
                ("body".to_owned(), event.body.clone()),
            ]))
        })
        .collect();
    Llsd::Map(HashMap::from([
        ("id".to_owned(), Llsd::Integer(id)),
        ("events".to_owned(), Llsd::Array(event_array)),
    ]))
    .to_llsd_xml()
}
