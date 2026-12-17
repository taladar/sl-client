//! Writes into a prim's contents, and who is told of each.
//!
//! A prim's contents are written five ways — an item dropped in, a script
//! made or dropped in, an item removed, an item moved out into the agent's
//! inventory, and an item's asset saved over a capability — and the two live
//! grids answer each differently enough that a viewer written against one
//! shows a stale Contents tab against the other. The differences are
//! [`ContentsPolicy`](crate::imitates::ContentsPolicy)'s, measured by the
//! `task-inventory` conformance case (`book/src/gridspec/building.md`
//! § Contents):
//!
//! - **Second Life sends the prim again, in full, to every viewer in sight
//!   after every write**, and the prim's record — the only thing that
//!   carries the contents serial — to every session holding it selected.
//!   OpenSim sends the record to the writer alone, selected or not, and the
//!   prim again only when a script lands or something is removed.
//! - **A script that starts moves Second Life's serial a second time**, and
//!   that second step is told with a `ReplyTaskInventory` nobody asked for.
//!   A script asked not to run is left stopped there and run anyway on
//!   OpenSim.
//! - **A remove on OpenSim files a copy of the item in the agent's Trash.**
//! - **A move leaves a copyable item where it was** on both, and says
//!   nothing: the serial does not move.
//!
//! What a write does to the listing is one store's business
//! ([`TaskInventory`](crate::world::TaskInventory)); this module decides what
//! is said about it, to the session that wrote and — as the
//! [`RegionChange`]s it returns — to the region's others.

use std::time::Instant;

use sl_proto::{
    AssetKey, AssetType, FolderType, InventoryItem, InventoryType, RegionLocalObjectId,
    RestoreItem, SaleType, ServerEvent, SimSession, TaskInventoryItem, TransactionId, prim_flags,
};
use sl_types::key::{AgentKey, InventoryFolderKey, InventoryKey, ObjectKey, OwnerKey};
use sl_types::money::LindenAmount;

use crate::assets::GridAssets;
use crate::imitates::{
    ContentsAudience, PrimResent, RemovedItem, SaveTold, ScriptStart, StoppedScript,
};
use crate::inventory::InventoryAnnouncement;
use crate::object_edits::Selection;
use crate::world::{RegionChange, SceneFixtures, announce_created_items, send_objects};

/// The kinds of write a grid tells of differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    /// An item dropped in.
    Drop,
    /// A script made or dropped in.
    Script,
    /// An item removed.
    Remove,
    /// An item's asset saved over a capability.
    Save,
}

/// Everything a contents write is answered from and into.
pub(crate) struct ContentsStores<'a> {
    /// The region's world.
    pub(crate) world: &'a mut SceneFixtures,
    /// The grid's assets, which a new script's body goes into.
    pub(crate) assets: &'a GridAssets,
    /// What this session holds selected.
    pub(crate) selection: &'a Selection,
    /// The session's own machine.
    pub(crate) sim: &'a mut SimSession,
}

/// Answers one drained [`ServerEvent`] if it is a write into a prim's
/// contents, or a question about a script in one. `None` for anything else.
pub(crate) fn answer_contents_write(
    stores: ContentsStores<'_>,
    rights: &crate::object_edits::GroupRights<'_>,
    announcement: InventoryAnnouncement,
    mint: &dyn Fn() -> uuid::Uuid,
    event: &ServerEvent,
    now: Instant,
) -> Option<Vec<RegionChange>> {
    let ContentsStores {
        world,
        assets,
        selection,
        sim,
    } = stores;
    let policy = world.contents;
    let refused = world.edit.refusals.contents;
    // Who may write into a prim: an agent that may modify it
    // ([`crate::object_rights`]).
    let editor = |world: &SceneFixtures, local_id: RegionLocalObjectId| {
        crate::object_rights::may(world, local_id, rights, sl_wire::Permissions::MODIFY)
    };
    match event {
        // An agent inventory item dropped into a prim. The simulator resolves
        // the item by id from the agent's *own* inventory rather than trusting
        // the copy the client sent, and mints a fresh task item id for it: a
        // task copy is a new item, not the same one in two places.
        ServerEvent::UpdateTaskInventory { local_id, item, .. } => {
            let object = world.object_by_local_id(*local_id)?;
            let editor = editor(world, *local_id);
            // An item the prim holds already: the contents tab's rename, which
            // writes the item back with its new name and description.
            if world
                .objects
                .contents(*local_id)
                .is_some_and(|held| held.items.iter().any(|held| held.item_id == item.item_id))
            {
                if !editor {
                    return Some(Vec::new());
                }
                let contents = world.objects.contents_mut(*local_id)?;
                if let Some(held) = contents
                    .items
                    .iter_mut()
                    .find(|held| held.item_id == item.item_id)
                {
                    held.name.clone_from(&item.name);
                    held.description.clone_from(&item.description);
                }
                contents.touch();
                let changes = tell(world, selection, sim, *local_id, Write::Drop, now);
                crate::changes::contents_written(world, *local_id, false);
                return Some(changes);
            }
            // An avatar who may not edit the prim drops into it only where it
            // allows drops, and never a script; refused, it is told as its
            // grid tells it.
            let allowed_drop = !editor;
            if allowed_drop
                && (object.update_flags & prim_flags::ALLOW_INVENTORY_DROP == 0
                    || InventoryType::from_code(i32::from(item.inv_type)) == InventoryType::Script)
            {
                if let Some(alert) = world.changes.refused_drop_alert {
                    crate::object_edits::send_alert(sim, alert, &[], now);
                }
                return Some(Vec::new());
            }
            let Some(source) = sim.agent_inventory().item(item.item_id).cloned() else {
                tracing::debug!(
                    "a task inventory write named item {}, which this agent does not hold",
                    item.item_id
                );
                if let Some(alert) = policy.unheld_drop_alert {
                    crate::object_edits::send_alert(sim, alert, &[], now);
                }
                return Some(Vec::new());
            };
            let contents = world.objects.contents_or_empty(*local_id)?;
            let mut dropped = task_item_from(&source, object.full_id, mint);
            dropped.name = contents.free_name(&dropped.name);
            // An object Second Life took names no asset to the viewer, but
            // the simulator holds one: a script reads its key in the prim
            // (`llGetInventoryKey`, `inventory/listing`).
            if dropped.asset_id.is_none() && dropped.inv_type == InventoryType::Object {
                dropped.asset_id = Some(AssetKey::from(mint()));
            }
            // An object this grid took goes in with the linkset it was taken
            // as, so a script can rez it from here.
            if let Some(linkset) = assets.taken_linkset(source.item_id) {
                assets.insert_taken_linkset(dropped.item_id, linkset);
            }
            contents.write(dropped);
            let changes = tell(world, selection, sim, *local_id, Write::Drop, now);
            crate::changes::contents_written(world, *local_id, allowed_drop);
            Some(changes)
        }
        // A script: made new, when the item names no id, or the agent's own
        // dropped in.
        ServerEvent::RezScript { local_id, params } => {
            let object = world.object_by_local_id(*local_id)?;
            let agent = sim.agent_id()?;
            // Nobody but the prim's editor puts a script into it, whether or
            // not it allows drops.
            if !editor(world, *local_id) {
                tell_refused(sim, refused.script, now);
                return Some(Vec::new());
            }
            let mut script = if params.item.item_id.uuid().is_nil() {
                new_script(&params.item, object.full_id, agent, mint)
            } else {
                // A script the agent does not hold is not said anything
                // about, on either grid.
                let source = sim.agent_inventory().item(params.item.item_id).cloned()?;
                task_item_from(&source, object.full_id, mint)
            };
            // A script with no body of its own — a new one, and on Second
            // Life one made in the inventory and never saved — gets the
            // grid's.
            if script.asset_id.is_none() {
                let body = AssetKey::from(mint());
                let _previous = assets
                    .write()
                    .insert(body, policy.new_script_body.as_bytes().to_vec());
                script.asset_id = Some(body);
            }
            let runs = params.enabled || policy.stopped_script == StoppedScript::RunAnyway;
            let item_id = script.item_id;
            let contents = world.objects.contents_or_empty(*local_id)?;
            script.name = contents.free_name(&script.name);
            contents.write(script);
            let mut changes = tell(world, selection, sim, *local_id, Write::Script, now);
            crate::changes::contents_written(world, *local_id, false);
            if runs {
                changes.extend(start_script(world, selection, sim, *local_id, item_id, now));
            }
            Some(changes)
        }
        ServerEvent::RemoveTaskInventory { local_id, item_id } => {
            let _object = world.object_by_local_id(*local_id)?;
            if !editor(world, *local_id) {
                tell_refused(sim, refused.remove, now);
                return Some(Vec::new());
            }
            let contents = world.objects.contents_mut(*local_id)?;
            let was_running = contents.running.contains(item_id);
            // An item the prim does not hold: nothing is said, on either grid.
            let removed = contents.remove(*item_id)?;
            if was_running && policy.script_start == ScriptStart::MovesSerial {
                contents.touch();
            }
            if policy.removed_item == RemovedItem::FiledInTrash
                && let Some(trash) = folder_of_type(sim, FolderType::Trash)
            {
                let filed = agent_item_from(&removed, trash, mint);
                sim.agent_inventory_mut().insert_item(filed.clone());
                announce_created_items(announcement, sim, &[filed], nil_transaction(), now);
            }
            let changes = tell(world, selection, sim, *local_id, Write::Remove, now);
            crate::changes::contents_written(world, *local_id, false);
            Some(changes)
        }
        // A copy into the agent's inventory. An item the agent may copy stays
        // in the prim, the serial stays where it was, and nobody is told
        // anything but the new item — on both grids.
        ServerEvent::MoveTaskInventory {
            local_id,
            folder_id,
            item_id,
        } => {
            let _object = world.object_by_local_id(*local_id)?;
            // Nothing is copied out of a prim the agent may not modify, on
            // either grid (OpenSim's `CanCopyObjectInventory`).
            if !editor(world, *local_id) {
                tell_refused(sim, refused.copy_out, now);
                return Some(Vec::new());
            }
            let contents = world.objects.contents_mut(*local_id)?;
            let held = contents
                .items
                .iter()
                .find(|held| held.item_id == *item_id)
                .cloned()?;
            let moved = agent_item_from(&held, *folder_id, mint);
            sim.agent_inventory_mut().insert_item(moved.clone());
            announce_created_items(announcement, sim, &[moved], nil_transaction(), now);
            if held.permissions.owner.contains(sl_wire::Permissions::COPY) {
                return Some(Vec::new());
            }
            // The one copy there is leaves the prim with it.
            let _taken = contents.remove(*item_id);
            let changes = tell(world, selection, sim, *local_id, Write::Remove, now);
            crate::changes::contents_written(world, *local_id, false);
            Some(changes)
        }
        // A save over an `Update*TaskInventory` capability. The asset and the
        // serial are the upload's own business ([`crate::uploads`], which ran
        // first); who hears of it is this module's.
        ServerEvent::CapsAssetUploaded { metadata, .. } => {
            let (task, item_type) = match &**metadata {
                sl_proto::CapsUploadMetadata::UpdateTaskItem { task_id, cap, .. } => {
                    (*task_id, saved_type(cap))
                }
                sl_proto::CapsUploadMetadata::UpdateScriptTask(request) => (request.task_id, None),
                _other => return None,
            };
            let local_id = world.local_id_of(task)?;
            if let Some(alert) = item_type.and_then(|item_type| policy.save_alert(item_type))
                && let Err(error) = sim.send_alert_message(alert, &[], &[], now)
            {
                tracing::warn!("telling of a saved task item failed: {error}");
            }
            let changes = tell(world, selection, sim, local_id, Write::Save, now);
            crate::changes::contents_written(world, local_id, false);
            Some(changes)
        }
        ServerEvent::RequestScriptRunning { object_id, item_id } => {
            let local_id = world.local_id_of(*object_id)?;
            let contents = world.objects.contents(local_id)?;
            let item = InventoryKey::from(*item_id);
            // A script the prim does not hold is not answered, nor one with no
            // instance (OpenSim's, after an upload that did not compile).
            let _held = contents.items.iter().find(|held| held.item_id == item)?;
            if contents.uncompiled.contains(&item) {
                return Some(Vec::new());
            }
            // The instance's flag, as its engine reads it; the item's own for
            // a script with no instance (one that does not compile on Second
            // Life, which reads as stopped).
            let running = world
                .script_instances
                .reads_running(*object_id, item)
                .unwrap_or_else(|| contents.running.contains(&item));
            if let Err(error) = sim.send_script_running_reply(*object_id, *item_id, running, now) {
                tracing::warn!("answering a script's run state failed: {error}");
            }
            Some(Vec::new())
        }
        ServerEvent::SetScriptRunning {
            object_id,
            item_id,
            running,
        } => {
            let local_id = world.local_id_of(*object_id)?;
            let contents = world.objects.contents_mut(local_id)?;
            let item = InventoryKey::from(*item_id);
            let _held = contents.items.iter().find(|held| held.item_id == item)?;
            if *running {
                let _was = contents.running.insert(item);
            } else {
                let _was = contents.running.remove(&item);
            }
            let _instance = world
                .script_instances
                .set_running(*object_id, item, *running);
            Some(Vec::new())
        }
        _other => None,
    }
}

/// The item type an `Update*TaskInventory` capability saves, by its name.
fn saved_type(cap: &str) -> Option<InventoryType> {
    match cap {
        sl_proto::CAP_UPDATE_NOTECARD_TASK_INVENTORY => Some(InventoryType::Notecard),
        sl_proto::CAP_UPDATE_GESTURE_TASK_INVENTORY => Some(InventoryType::Gesture),
        _other => None,
    }
}

/// A transaction id that names no transaction.
fn nil_transaction() -> TransactionId {
    TransactionId::from(uuid::Uuid::nil())
}

/// Starts the script `item_id` of the prim `local_id`: it is running from
/// here on, and where the grid's serial counts that, the sessions holding the
/// prim selected are sent the listing's new serial in a `ReplyTaskInventory`
/// none of them asked for.
fn start_script(
    world: &mut SceneFixtures,
    selection: &Selection,
    sim: &mut SimSession,
    local_id: RegionLocalObjectId,
    item_id: InventoryKey,
    now: Instant,
) -> Vec<RegionChange> {
    let policy = world.contents;
    let Some(task) = world
        .object_by_local_id(local_id)
        .map(|object| object.full_id)
    else {
        return Vec::new();
    };
    let Some(contents) = world.objects.contents_mut(local_id) else {
        return Vec::new();
    };
    let _was = contents.running.insert(item_id);
    if policy.script_start != ScriptStart::MovesSerial {
        return Vec::new();
    }
    contents.touch();
    if selection.contains(&local_id)
        && let Err(error) = sim.serve_task_inventory(task, contents.serial, &contents.items, now)
    {
        tracing::warn!("telling of a started script failed: {error}");
    }
    vec![RegionChange::ContentsListed { local_id }]
}

/// Sends a writer refused a write into a prim's contents `alert`, where its
/// grid says anything ([`ContentsRefusals`](crate::imitates::ContentsRefusals)).
fn tell_refused(sim: &mut SimSession, alert: Option<crate::imitates::NoBuildAlert>, now: Instant) {
    if let Some(alert) = alert {
        crate::object_edits::send_alert(sim, alert, &[], now);
    }
}

/// Says what a grid says of a write into the prim `local_id`: to the session
/// that wrote, here, and to the region's others as the changes returned.
fn tell(
    world: &mut SceneFixtures,
    selection: &Selection,
    sim: &mut SimSession,
    local_id: RegionLocalObjectId,
    write: Write,
    now: Instant,
) -> Vec<RegionChange> {
    let policy = world.contents;
    let mut changes = Vec::new();
    // The prim's flags say whether it holds a script, which is why a grid
    // that sends a prim again at all sends it when one lands or leaves.
    let scripted = world.objects.contents(local_id).is_some_and(|held| {
        held.items
            .iter()
            .any(|item| item.inv_type == InventoryType::Script)
    });
    if let Some(mut object) = world.object_mut(local_id) {
        if scripted {
            object.update_flags |= prim_flags::SCRIPTED;
        } else {
            object.update_flags &= !prim_flags::SCRIPTED;
        }
    }
    world.objects.settle_inventory_flag(local_id);
    let resent =
        policy.resends == PrimResent::EveryWrite || matches!(write, Write::Script | Write::Remove);
    if resent && let Some(object) = world.object_by_local_id(local_id) {
        if let Err(error) = send_objects(sim, std::slice::from_ref(&object), now) {
            tracing::warn!("sending a written prim again failed: {error}");
        }
        changes.push(RegionChange::Updated(Box::new(object)));
    }
    // The record, with its advanced contents serial. OpenSim's save tells the
    // saver with an alert and sends no record.
    if write == Write::Save && policy.save_told == SaveTold::Alert {
        return changes;
    }
    let Some(properties) = world.record_of(local_id) else {
        return changes;
    };
    let (to_writer, to_selectors) = match world.properties.contents_change_told_to {
        ContentsAudience::Selectors => (selection.contains(&local_id), true),
        ContentsAudience::Writer => (true, false),
    };
    if to_writer && let Err(error) = sim.send_object_properties(&properties, now) {
        tracing::warn!("pushing a written prim's contents serial failed: {error}");
    }
    if to_selectors {
        changes.push(RegionChange::PropertiesChanged {
            local_id,
            properties: Box::new(properties),
        });
    }
    changes
}

/// What the region's sessions are told of a write a **script** made into the
/// prim `local_id`'s contents — no session wrote it, so only the half of
/// [`tell`] that goes to the region: the prim sent again where its grid sends
/// it for the write (on Second Life after every write, on OpenSim when a
/// script lands or an item leaves — `script` says so), and its record, with
/// the advanced serial, to the sessions holding it selected where the grid
/// tells them.
pub(crate) fn told_by_script(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    script: bool,
) -> Vec<RegionChange> {
    let policy = world.contents;
    let mut changes = Vec::new();
    let scripted = world.objects.contents(local_id).is_some_and(|held| {
        held.items
            .iter()
            .any(|item| item.inv_type == InventoryType::Script)
    });
    if let Some(mut object) = world.object_mut(local_id) {
        if scripted {
            object.update_flags |= prim_flags::SCRIPTED;
        } else {
            object.update_flags &= !prim_flags::SCRIPTED;
        }
    }
    if (policy.resends == PrimResent::EveryWrite || script)
        && let Some(object) = world.object_by_local_id(local_id)
    {
        changes.push(RegionChange::Updated(Box::new(object)));
    }
    if world.properties.contents_change_told_to == ContentsAudience::Selectors
        && let Some(properties) = world.record_of(local_id)
    {
        changes.push(RegionChange::PropertiesChanged {
            local_id,
            properties: Box::new(properties),
        });
    }
    changes
}

/// The folder of the agent's inventory that is of `folder_type`.
fn folder_of_type(sim: &SimSession, folder_type: FolderType) -> Option<InventoryFolderKey> {
    let code = folder_type.to_code();
    sim.agent_inventory()
        .folders()
        .find(|folder| folder.folder_type == code)
        .map(|folder| folder.folder_id)
}

/// The script a `RezScript` naming no item makes: the name, the description
/// and the masks the client sent, the agent as its creator and owner, and no
/// body yet.
fn new_script(
    asked: &RestoreItem,
    task: ObjectKey,
    agent: AgentKey,
    mint: &dyn Fn() -> uuid::Uuid,
) -> TaskInventoryItem {
    TaskInventoryItem {
        item_id: InventoryKey::from(mint()),
        parent_task: task,
        permissions: asked.permissions,
        creator_id: agent,
        last_owner_id: agent,
        owner: OwnerKey::Agent(agent),
        group: None,
        group_owned: false,
        asset_id: None,
        asset_type: AssetType::ScriptText,
        inv_type: InventoryType::Script,
        flags: 0,
        sale_type: SaleType::NotForSale,
        sale_price: LindenAmount(0),
        name: asked.name.clone(),
        description: asked.description.clone(),
        creation_date: asked.creation_date,
    }
}

/// The task-inventory entry an agent inventory item becomes when it is dropped
/// into a prim.
///
/// The item id is **fresh**: a task copy is a new item that happens to name the
/// same asset. Everything else is carried across from the item the simulator
/// holds, not from the copy the client sent. An item with no asset yet — a
/// script made in a Second Life inventory and never saved — has none here
/// either.
pub(crate) fn task_item_from(
    source: &InventoryItem,
    task: ObjectKey,
    mint: &dyn Fn() -> uuid::Uuid,
) -> TaskInventoryItem {
    TaskInventoryItem {
        item_id: InventoryKey::from(mint()),
        parent_task: task,
        permissions: source.permissions,
        creator_id: source.creator_id,
        last_owner_id: AgentKey::from(source.last_owner_id),
        owner: source.owner,
        group: source.group,
        group_owned: source.owner.is_group(),
        asset_id: (!source.asset_id.is_nil()).then(|| AssetKey::from(source.asset_id)),
        asset_type: AssetType::from_code(i32::from(source.item_type)),
        inv_type: InventoryType::from_code(i32::from(source.inv_type)),
        flags: source.flags,
        sale_type: SaleType::from_code(source.sale_type),
        sale_price: source.sale_price.clone().unwrap_or(LindenAmount(0)),
        name: source.name.clone(),
        description: source.description.clone(),
        creation_date: source.creation_date,
    }
}

/// The agent inventory item a prim's `held` item becomes in `folder`: a new
/// item under a new id, naming the same asset and keeping the name it had in
/// the prim.
pub(crate) fn agent_item_from(
    held: &TaskInventoryItem,
    folder: InventoryFolderKey,
    mint: &dyn Fn() -> uuid::Uuid,
) -> InventoryItem {
    let narrow = |code: i32| i8::try_from(code).unwrap_or(-1);
    InventoryItem {
        item_id: InventoryKey::from(mint()),
        folder_id: folder,
        name: held.name.clone(),
        description: held.description.clone(),
        asset_id: held
            .asset_id
            .as_ref()
            .map_or_else(uuid::Uuid::nil, AssetKey::uuid),
        item_type: narrow(held.asset_type.to_code()),
        inv_type: narrow(held.inv_type.to_code()),
        flags: held.flags,
        sale_type: held.sale_type.to_code(),
        sale_price: (held.sale_type != SaleType::NotForSale).then(|| held.sale_price.clone()),
        creation_date: held.creation_date,
        owner: held.owner,
        last_owner_id: held.last_owner_id.uuid(),
        creator_id: held.creator_id,
        group: held.group,
        permissions: held.permissions,
    }
}

/// Why the agent of `rights` may not be handed an uploader for the save
/// `ask` names, in OpenSim's words, or `None` where it may
/// (`UpdateItemAsset.cs`, `UpdateScriptTaskInventory` and the notecard
/// family's handler):
///
/// - a prim the region does not have: `object not found`;
/// - one the agent may not modify ([`crate::object_rights`], OpenSim's
///   `CanEditObjectInventory`): `No permissions to edit objec`, truncated as
///   OpenSim truncates it;
/// - for a script, one the prim does not hold or the agent may not both
///   modify and copy (OpenSim's `CanEditScript`, through `CanViewScript`):
///   `No permissions to edit script`.
///
/// Second Life refuses the same saves, as a viewer that may not modify a
/// prim is never offered its contents to save; its words for a refusal have
/// not been measured, so both flavours say OpenSim's.
pub(crate) fn upload_refusal(
    world: &SceneFixtures,
    rights: &crate::object_edits::GroupRights<'_>,
    ask: &sl_proto::TaskItemUploadAsk,
) -> Option<&'static str> {
    let Some(local_id) = world.local_id_of(ask.task()) else {
        return Some("object not found");
    };
    if !crate::object_rights::may(world, local_id, rights, sl_wire::Permissions::MODIFY) {
        return Some("No permissions to edit objec");
    }
    if !ask.is_script() {
        return None;
    }
    let editable = world.objects.contents(local_id).is_some_and(|contents| {
        contents
            .items
            .iter()
            .find(|held| held.item_id == ask.item())
            .is_some_and(|held| {
                item_rights(held, rights)
                    .contains(sl_wire::Permissions::MODIFY.union(sl_wire::Permissions::COPY))
            })
    });
    (!editable).then_some("No permissions to edit script")
}

/// What the agent of `rights` may do with the item `held` in a prim: OpenSim's
/// `GetObjectItemPermissions`. Its owner holds the item's owner mask; a member
/// of its group the group mask, or the owner mask where the group owns it and
/// the member may manipulate its objects; anybody else nothing, whatever the
/// everyone mask says.
fn item_rights(
    held: &TaskInventoryItem,
    rights: &crate::object_edits::GroupRights<'_>,
) -> sl_wire::Permissions {
    if held.owner == OwnerKey::Agent(rights.agent) {
        return held.permissions.owner;
    }
    let Some(group) = held.group.filter(|group| rights.groups.is_member(*group)) else {
        return sl_wire::Permissions::NONE;
    };
    if held.owner == OwnerKey::Group(group)
        && rights
            .groups
            .may(group, crate::groups::POWER_OBJECT_MANIPULATE)
    {
        return held.permissions.owner;
    }
    held.permissions.group
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{CapsDispatch, CapsRequest, SimCaps};
    use sl_types::lsl::Vector;

    use super::*;
    use crate::imitates::ImitatedGrid;
    use crate::object_edits::GroupRights;

    /// The owner of the prim and its script.
    const OWNER: u128 = 0x1;

    /// An avatar who owns nothing in the region.
    const STRANGER: u128 = 0x2;

    /// The prim's id.
    fn prim_id() -> ObjectKey {
        ObjectKey::from(uuid::Uuid::from_u128(0x10))
    }

    /// The script's id.
    fn script_id() -> InventoryKey {
        InventoryKey::from(uuid::Uuid::from_u128(0x11))
    }

    /// A region holding one prim of [`OWNER`]'s whose owner, everyone and
    /// script masks are all of them, holding one script of [`OWNER`]'s.
    fn world() -> SceneFixtures {
        let origin = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let owner = AgentKey::from(uuid::Uuid::from_u128(OWNER));
        let mut prim = crate::world::box_prim(
            RegionLocalObjectId(1),
            prim_id(),
            owner,
            origin.clone(),
            origin,
        );
        let mut properties = crate::world::default_object_properties(&prim);
        properties.permissions.everyone = sl_wire::Permissions::ALL;
        prim.properties = Some(properties);
        let script = TaskInventoryItem {
            item_id: script_id(),
            parent_task: prim_id(),
            permissions: sl_wire::Permissions5 {
                base: sl_wire::Permissions::ALL,
                owner: sl_wire::Permissions::ALL,
                group: sl_wire::Permissions::ALL,
                everyone: sl_wire::Permissions::ALL,
                next_owner: sl_wire::Permissions::ALL,
            },
            creator_id: owner,
            last_owner_id: owner,
            owner: OwnerKey::Agent(owner),
            group: None,
            group_owned: false,
            asset_id: None,
            asset_type: AssetType::ScriptText,
            inv_type: InventoryType::Script,
            flags: 0,
            sale_type: SaleType::NotForSale,
            sale_price: LindenAmount(0),
            name: "script".to_owned(),
            description: String::new(),
            creation_date: 0,
        };
        let mut world = SceneFixtures::new();
        world.objects.push(prim);
        let held = world.add_task_inventory(
            RegionLocalObjectId(1),
            crate::world::TaskInventory::stated(1, vec![script]),
        );
        assert!(held.is_ok(), "the prim took no contents");
        world
    }

    /// The ask a viewer's request on `cap` makes, for `body`.
    fn ask(cap: &str, body: &str) -> Result<sl_proto::TaskItemUploadAsk, String> {
        let mut next: u128 = 0;
        let mut caps = SimCaps::new(
            "http://127.0.0.1:9000/"
                .parse()
                .map_err(|error| format!("{error}"))?,
            uuid::Uuid::from_u128(0x5eed),
            move || {
                next = next.wrapping_add(1);
                uuid::Uuid::from_u128(next)
            },
        );
        let mut sim = SimSession::new(sl_proto::RegionHandle(0), Instant::now());
        let granted = caps.grant(&[cap.to_owned()]);
        let url: url::Url = granted
            .get(cap)
            .ok_or_else(|| format!("{cap} was not granted"))?
            .parse()
            .map_err(|error| format!("{error}"))?;
        let request = CapsRequest {
            method: "POST",
            path: url.path(),
            query: None,
            range: None,
            if_modified_since: None,
            destination: None,
            body: body.as_bytes(),
        };
        match caps.dispatch(&mut sim, &request) {
            CapsDispatch::TaskItemUpload(ask) => Ok(ask),
            other => Err(format!("a save on {cap} was answered {other:?}")),
        }
    }

    /// Runs `body` with the rights of the avatar `agent`, a member of no
    /// group.
    fn as_agent<R>(agent: u128, body: impl FnOnce(&GroupRights<'_>) -> R) -> R {
        let groups = crate::groups::AgentGroups::default();
        let policy = ImitatedGrid::SecondLife.groups_policy();
        let rights = GroupRights {
            agent: AgentKey::from(uuid::Uuid::from_u128(agent)),
            groups: &groups,
            policy: &policy,
            estate_manager: false,
            god: false,
        };
        body(&rights)
    }

    /// A script or notecard save into a prim is let through for its owner
    /// and refused for a stranger, as OpenSim refuses it, even where the prim
    /// and the script grant everyone every right; a script the prim does not
    /// hold is refused even its owner, and a prim the region does not have
    /// anybody.
    #[test]
    fn only_who_may_modify_a_prim_saves_into_it() -> Result<(), String> {
        let world = world();
        let script =
            sl_wire::build_update_script_task_request(prim_id(), script_id(), true, "mono", None);
        let notecard = sl_wire::build_update_task_item_asset_request(prim_id(), script_id());
        let script = ask(sl_proto::CAP_UPDATE_SCRIPT_TASK, &script)?;
        let notecard = ask("UpdateNotecardTaskInventory", &notecard)?;
        for save in [&script, &notecard] {
            assert_eq!(
                as_agent(OWNER, |rights| upload_refusal(&world, rights, save)),
                None
            );
            assert_eq!(
                as_agent(STRANGER, |rights| upload_refusal(&world, rights, save)),
                Some("No permissions to edit objec")
            );
        }
        let elsewhere = ask(
            sl_proto::CAP_UPDATE_SCRIPT_TASK,
            &sl_wire::build_update_script_task_request(
                ObjectKey::from(uuid::Uuid::from_u128(0x99)),
                script_id(),
                true,
                "mono",
                None,
            ),
        )?;
        assert_eq!(
            as_agent(OWNER, |rights| upload_refusal(&world, rights, &elsewhere)),
            Some("object not found")
        );
        let unheld = ask(
            sl_proto::CAP_UPDATE_SCRIPT_TASK,
            &sl_wire::build_update_script_task_request(
                prim_id(),
                InventoryKey::from(uuid::Uuid::from_u128(0x98)),
                true,
                "mono",
                None,
            ),
        )?;
        assert_eq!(
            as_agent(OWNER, |rights| upload_refusal(&world, rights, &unheld)),
            Some("No permissions to edit script")
        );
        Ok(())
    }
}
