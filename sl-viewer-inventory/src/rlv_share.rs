//! What the viewer does to `#RLV` on its own, carried out against the
//! inventory: filing a folder an object or an agent gave into `#RLV`, and
//! renaming an object worn from it so its name says its point
//! (`RLVaSharedInvAutoRename`). The decisions are `sl_rlv`'s
//! ([`plan_give_to_rlv`], [`plan_rename_on_wear`]); what is here creates,
//! moves and renames, and waits for each step to land.
//!
//! **Give to `#RLV`.** The offer card accepts such an offer into `#RLV` and
//! says so with an [`RlvGiveAccepted`]. The folder then has to arrive: an
//! agent's gift and an OpenSim object's are in the inventory already, under
//! the offer's id, while a Second Life object's comes with the accept, under
//! an id of its own, so it is recognised as a new folder of the offered name.
//! Once it is in, the folders its name asks for are made one after the other —
//! each only once the grid says the last exists, under the id the grid gave it,
//! which Second Life's AIS3 mints itself — and it is moved to the last and
//! renamed. When the inventory shows it there, an object's offer is reported
//! to the `@notify` subscribers as `accepted_in_rlv inv_offer <path>`
//! (`RlvGiveToRLVTaskOffer::onOfferCompleted`, `rlvinventory.cpp:648`).
//!
//! **Rename on wear.** Each attachment that comes on is looked at once its
//! point is known (`RlvHandler::onAttach` → `RlvRenameOnWearObserver`,
//! `rlvhandler.cpp:986`), at login too, as the reference's observer runs for
//! every attachment that rezzes in.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    Command, FolderType, InventoryFolderKey, InventoryKey, SlCommand, SlEvent, SlIdentity,
    SlSessionEvent, Uuid,
};
use sl_viewer_settings::ViewerSettings;

use crate::inventory::{InventoryModel, folder_page_query, query_folder_page};
use crate::inventory_actions::WornAttachments;
use crate::world_api::rlv::{
    SETTING_ENABLE_SHARED_WEAR, SETTING_SHARED_INV_AUTO_RENAME, rlv_flag, rlv_is_enabled,
    rlv_shared_settings,
};
use crate::world_api::rlv_inventory::{
    RlvGivePlan, RlvInventoryMirror, RlvNotifyLine, RlvRenameOnWear, RlvSharedInventory,
    SHARED_ROOT_FOLDER, own_outfit, plan_give_to_rlv, plan_rename_on_wear,
};
use crate::world_api::{AvatarState, ObjectState};

/// How long an accepted offer's folder may take to arrive, in seconds, before
/// it is given up on.
const ARRIVAL_TIMEOUT_SECONDS: f64 = 120.0;

/// How long a move and rename may take to show in the inventory, in seconds,
/// before they are sent again.
const SETTLE_SECONDS: f64 = 10.0;

/// How often a move and rename is sent before it is given up on. The
/// reference renames again whenever it finds the old name back
/// (`RlvGiveToRLVOffer::moveAndRename`): a Second Life `BulkUpdateInventory`
/// later in the offer's transaction restates the folder under it.
const MAX_SENDS: u8 = 3;

/// How long a worn object's point may take to be known, in seconds, before
/// rename on wear gives it up.
const POINT_TIMEOUT_SECONDS: f64 = 30.0;

/// An offer of a give-to-`#RLV` folder the user accepted, written by the offer
/// card for the inventory to file.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct RlvGiveAccepted {
    /// The offer's id: an agent's gift's, and an OpenSim object's, folder id.
    pub offer_id: Uuid,
    /// The folder the offer names, where it names one.
    pub folder: Option<InventoryFolderKey>,
    /// The folder's name, unquoted.
    pub name: String,
    /// Whether an object made the offer, which alone is reported to `@notify`.
    pub from_object: bool,
}

/// Where one accepted folder is on its way into `#RLV`.
#[derive(Debug, Clone)]
enum GiveStep {
    /// Waiting for the folder to be in the inventory. `known` are the folders
    /// of its name there were at the accept, which it is not.
    Arriving {
        /// Folders of the offered name that were there before.
        known: HashSet<InventoryFolderKey>,
    },
    /// Making the folders of the path, one at a time.
    Creating {
        /// The given folder.
        folder: InventoryFolderKey,
        /// Where it goes.
        plan: RlvGivePlan,
        /// How many of [`RlvGivePlan::create`] exist already.
        made: usize,
        /// The last folder of the path made so far.
        parent: InventoryFolderKey,
        /// The id the create in flight asked for.
        requested: InventoryFolderKey,
    },
    /// Moved and renamed; waiting for the inventory to show it.
    Settling {
        /// The given folder.
        folder: InventoryFolderKey,
        /// Where it goes.
        plan: RlvGivePlan,
        /// The folder it goes into.
        destination: InventoryFolderKey,
        /// When the move and rename were last sent.
        sent_at: f64,
        /// How often they were sent.
        sends: u8,
    },
}

/// One accepted folder on its way into `#RLV`.
#[derive(Debug, Clone)]
struct PendingGive {
    /// What the offer said.
    offer: RlvGiveAccepted,
    /// When the offer was accepted.
    accepted_at: f64,
    /// Where it is.
    step: GiveStep,
}

/// The accepted give-to-`#RLV` folders not yet filed.
#[derive(Resource, Debug, Default)]
struct PendingGives {
    /// Oldest first.
    gives: Vec<PendingGive>,
}

/// The `#RLV` folder (`RlvInventory::getSharedRootID`, `rlvinventory.cpp:240`):
/// of the top-level folders of that name the first with sub-folders, else the
/// last.
#[must_use]
pub fn shared_root_folder(model: &InventoryModel) -> Option<InventoryFolderKey> {
    let root = model.agent_root()?;
    let mut found = None;
    for &folder in model.child_folders_of(root) {
        if model
            .folder_info(folder)
            .is_some_and(|info| info.name == SHARED_ROOT_FOLDER)
        {
            found = Some(folder);
            if !model.child_folders_of(folder).is_empty() {
                break;
            }
        }
    }
    found
}

/// The folders named `name` anywhere in the agent's inventory.
fn folders_named(model: &InventoryModel, name: &str) -> HashSet<InventoryFolderKey> {
    let Some(root) = model.agent_root() else {
        return HashSet::new();
    };
    model
        .subtree_folders(root)
        .into_iter()
        .filter(|&folder| {
            model
                .folder_info(folder)
                .is_some_and(|info| info.name == name)
        })
        .collect()
}

/// The given folder, once it is in the inventory: the one the offer names, or
/// the one under the offer's id, or a new one of the offered name.
fn arrived_folder(
    model: &InventoryModel,
    offer: &RlvGiveAccepted,
    known: &HashSet<InventoryFolderKey>,
) -> Option<InventoryFolderKey> {
    let by_offer = InventoryFolderKey::from(offer.offer_id);
    offer
        .folder
        .filter(|&folder| model.folder_info(folder).is_some())
        .or_else(|| model.folder_info(by_offer).map(|_| by_offer))
        .or_else(|| {
            let mut fresh: Vec<InventoryFolderKey> = folders_named(model, &offer.name)
                .difference(known)
                .copied()
                .collect();
            fresh.sort_unstable();
            fresh.first().copied()
        })
}

/// The create of the next folder of the path, under `parent`.
fn create_folder(name: &str, parent: InventoryFolderKey) -> (InventoryFolderKey, Command) {
    let requested = InventoryFolderKey::from(Uuid::new_v4());
    (
        requested,
        Command::CreateInventoryFolder {
            folder_id: requested,
            parent_id: parent,
            folder_type: FolderType::None,
            name: name.to_owned(),
        },
    )
}

/// Move `folder` into `destination` and rename it, as
/// `RlvGiveToRLVOffer::moveAndRename` does, and ask for both folders again.
fn move_and_rename(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    destination: InventoryFolderKey,
    name: &str,
    commands: &mut MessageWriter<SlCommand>,
) {
    let folder_type = model
        .folder_info(folder)
        .map_or(FolderType::None, |info| info.folder_type);
    commands.write(SlCommand(Command::MoveInventoryFolder {
        folder_id: folder,
        parent_id: destination,
    }));
    commands.write(SlCommand(Command::UpdateInventoryFolder {
        folder_id: folder,
        parent_id: destination,
        folder_type,
        name: name.to_owned(),
    }));
    commands.write(SlCommand(Command::QueryInventoryFolders));
    query_folder_page(destination, commands);
}

/// Note every accepted give-to-`#RLV` offer.
fn note_rlv_gives(
    mut accepted: MessageReader<RlvGiveAccepted>,
    model: Res<InventoryModel>,
    time: Res<Time>,
    mut pending: ResMut<PendingGives>,
) {
    for offer in accepted.read() {
        info!(
            "rlv: filing the folder {:?} into #RLV once it arrives",
            offer.name
        );
        let known = folders_named(&model, &offer.name);
        pending.gives.push(PendingGive {
            offer: offer.clone(),
            accepted_at: time.elapsed_secs_f64(),
            step: GiveStep::Arriving { known },
        });
    }
}

/// What filing the given folders reads and writes.
#[derive(bevy::ecs::system::SystemParam)]
struct GiveContext<'w> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// Its copy for the RLV rules.
    mirror: Res<'w, RlvInventoryMirror>,
    /// The settings names are read under.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The clock.
    time: Res<'w, Time>,
}

/// Carry every accepted folder one step further into `#RLV`.
fn file_rlv_gives(
    mut events: MessageReader<SlEvent>,
    context: GiveContext,
    mut pending: ResMut<PendingGives>,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<RlvNotifyLine>,
) {
    let created: HashMap<InventoryFolderKey, InventoryFolderKey> = events
        .read()
        .filter_map(|event| match &event.0 {
            SlSessionEvent::InventoryFolderCreated { requested, folder } => {
                Some((*requested, folder.folder_id))
            }
            _ => None,
        })
        .collect();
    if pending.gives.is_empty() {
        return;
    }
    let GiveContext {
        model,
        mirror,
        settings,
        time,
    } = context;
    let now = time.elapsed_secs_f64();
    let shared_settings = rlv_shared_settings(settings.as_deref());
    let shared = RlvSharedInventory::new(&*mirror, &shared_settings);
    pending.gives.retain_mut(|give| {
        let next = match &give.step {
            GiveStep::Arriving { known } => {
                let Some(folder) = arrived_folder(&model, &give.offer, known) else {
                    if now - give.accepted_at > ARRIVAL_TIMEOUT_SECONDS {
                        warn!(
                            "rlv: the folder {:?} accepted into #RLV never arrived",
                            give.offer.name
                        );
                        return false;
                    }
                    return true;
                };
                // The folder's own name decides, as the reference reads it
                // off the folder that arrived.
                let name = model
                    .folder_info(folder)
                    .map_or_else(|| give.offer.name.clone(), |info| info.name.clone());
                let Some(plan) = plan_give_to_rlv(&name, &shared) else {
                    info!("rlv: {name:?} names no place in #RLV; left where it is");
                    return false;
                };
                let found = InventoryFolderKey::from(plan.found);
                match plan.create.first() {
                    Some(first) => {
                        let (requested, create) = create_folder(first, found);
                        commands.write(SlCommand(create));
                        GiveStep::Creating {
                            folder,
                            plan,
                            made: 0,
                            parent: found,
                            requested,
                        }
                    }
                    None => {
                        move_and_rename(&model, folder, found, &plan.name, &mut commands);
                        GiveStep::Settling {
                            folder,
                            plan,
                            destination: found,
                            sent_at: now,
                            sends: 1,
                        }
                    }
                }
            }
            GiveStep::Creating {
                folder,
                plan,
                made,
                parent,
                requested,
            } => {
                let Some(&made_folder) = created.get(requested) else {
                    return true;
                };
                let made = made.saturating_add(1);
                if let Some(name) = plan.create.get(made) {
                    let (requested, create) = create_folder(name, made_folder);
                    commands.write(SlCommand(create));
                    GiveStep::Creating {
                        folder: *folder,
                        plan: plan.clone(),
                        made,
                        parent: made_folder,
                        requested,
                    }
                } else {
                    debug!("rlv: made {:?} under {parent:?}", plan.create);
                    move_and_rename(&model, *folder, made_folder, &plan.name, &mut commands);
                    GiveStep::Settling {
                        folder: *folder,
                        plan: plan.clone(),
                        destination: made_folder,
                        sent_at: now,
                        sends: 1,
                    }
                }
            }
            GiveStep::Settling {
                folder,
                plan,
                destination,
                sent_at,
                sends,
            } => {
                let settled = model.folder_info(*folder).is_some_and(|info| {
                    info.parent_id == Some(*destination) && info.name == plan.name
                });
                if settled {
                    info!("rlv: filed a given folder as #RLV/{}", plan.path);
                    if give.offer.from_object {
                        notices.write(RlvNotifyLine(format!(
                            "accepted_in_rlv inv_offer {}",
                            plan.path
                        )));
                    }
                    return false;
                }
                if now - sent_at < SETTLE_SECONDS {
                    return true;
                }
                if *sends >= MAX_SENDS {
                    warn!(
                        "rlv: the given folder {folder:?} did not move to #RLV/{}",
                        plan.path
                    );
                    return false;
                }
                move_and_rename(&model, *folder, *destination, &plan.name, &mut commands);
                GiveStep::Settling {
                    folder: *folder,
                    plan: plan.clone(),
                    destination: *destination,
                    sent_at: now,
                    sends: sends.saturating_add(1),
                }
            }
        };
        give.step = next;
        true
    });
}

/// Rename on wear's memory: which attachments it has seen, which wait for
/// their point, and which items wait for the folder made for them.
#[derive(Resource, Debug, Default)]
struct RenameOnWear {
    /// The worn items seen so far.
    seen: HashSet<InventoryKey>,
    /// Items just worn whose point is not known yet, with when they came on.
    waiting: HashMap<InventoryKey, f64>,
    /// Items to move into a folder being made, by the id its create asked for.
    moving: HashMap<InventoryFolderKey, InventoryKey>,
}

/// What rename on wear reads.
#[derive(bevy::ecs::system::SystemParam)]
struct WornContext<'w> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// Its copy for the RLV rules.
    mirror: Res<'w, RlvInventoryMirror>,
    /// What is worn, by item.
    worn: Res<'w, WornAttachments>,
    /// The object mirror, for where each attachment is.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatar mirror, for the agent's avatar.
    avatars: Option<Res<'w, AvatarState>>,
    /// Who the agent is.
    identity: Option<Res<'w, SlIdentity>>,
    /// The settings.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The clock.
    time: Res<'w, Time>,
}

/// Whether rename on wear is on: RLV on, `RLVaSharedInvAutoRename` on and
/// shared wear off (`RlvRenameOnWearObserver::doneIdle`).
fn rename_on_wear_enabled(settings: Option<&ViewerSettings>) -> bool {
    rlv_is_enabled(settings)
        && rlv_flag(settings, SETTING_SHARED_INV_AUTO_RENAME)
        && !rlv_flag(settings, SETTING_ENABLE_SHARED_WEAR)
}

/// Rename each object worn from `#RLV` whose name says no point.
fn rename_rlv_items_on_wear(
    mut events: MessageReader<SlEvent>,
    context: WornContext,
    mut state: ResMut<RenameOnWear>,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0 else {
            continue;
        };
        if let Some(item) = state.moving.remove(requested) {
            commands.write(SlCommand(Command::MoveInventoryItem {
                item_id: item,
                folder_id: folder.folder_id,
                new_name: String::new(),
            }));
            query_folder_page(folder.folder_id, &mut commands);
        }
    }
    let WornContext {
        model,
        mirror,
        worn,
        objects,
        avatars,
        identity,
        settings,
        time,
    } = context;
    let now = time.elapsed_secs_f64();
    if worn.is_changed() {
        let came: Vec<InventoryKey> = worn.items.difference(&state.seen).copied().collect();
        state.seen.clone_from(&worn.items);
        if rename_on_wear_enabled(settings.as_deref()) {
            for item in came {
                let _previous = state.waiting.insert(item, now);
            }
        }
    }
    if state.waiting.is_empty() {
        return;
    }
    let (Some(objects), Some(avatars), Some(agent)) = (
        objects.as_deref(),
        avatars.as_deref(),
        identity.as_deref().and_then(|identity| identity.agent_id),
    ) else {
        return;
    };
    let outfit = own_outfit(&mirror, objects, avatars, agent);
    let shared_settings = rlv_shared_settings(settings.as_deref());
    let shared = RlvSharedInventory::new(&*mirror, &shared_settings);
    let RenameOnWear {
        waiting, moving, ..
    } = &mut *state;
    waiting.retain(|&item, &mut since| {
        let Some(point) = outfit
            .attachments()
            .find(|attachment| attachment.item == Some(item.uuid()))
            .map(|attachment| attachment.point)
        else {
            return now - since < POINT_TIMEOUT_SECONDS;
        };
        if let Some(plan) = plan_rename_on_wear(item.uuid(), point, &shared) {
            for command in rename_commands(&model, plan, moving) {
                commands.write(SlCommand(command));
            }
        }
        false
    });
}

/// The commands that carry out one rename on wear: an item renamed in place,
/// as the inventory's own rename does it; a folder renamed; or a folder made,
/// with the item noted in `moving` to follow once it exists.
fn rename_commands(
    model: &InventoryModel,
    plan: RlvRenameOnWear,
    moving: &mut HashMap<InventoryFolderKey, InventoryKey>,
) -> Vec<Command> {
    match plan {
        RlvRenameOnWear::Item { item, name } => {
            let item = InventoryKey::from(item);
            let Some(info) = model.find_item(item) else {
                return Vec::new();
            };
            info!("rlv: renaming {:?} to {name:?}, as worn", info.name);
            vec![
                Command::MoveInventoryItem {
                    item_id: item,
                    folder_id: info.folder_id,
                    new_name: name,
                },
                folder_page_query(info.folder_id),
            ]
        }
        RlvRenameOnWear::Folder { folder, name } => {
            let folder = InventoryFolderKey::from(folder);
            let Some(info) = model.folder_info(folder) else {
                return Vec::new();
            };
            let Some(parent) = info.parent_id else {
                return Vec::new();
            };
            info!(
                "rlv: renaming the folder {:?} to {name:?}, as worn",
                info.name
            );
            vec![
                Command::UpdateInventoryFolder {
                    folder_id: folder,
                    parent_id: parent,
                    folder_type: info.folder_type,
                    name,
                },
                Command::QueryInventoryFolders,
            ]
        }
        RlvRenameOnWear::NewFolder { parent, name, item } => {
            info!("rlv: making {name:?} for a worn object that may not be renamed");
            let (requested, create) = create_folder(&name, InventoryFolderKey::from(parent));
            let _previous = moving.insert(requested, InventoryKey::from(item));
            vec![create]
        }
        other => {
            warn!("rlv: no way to carry out {other:?}");
            Vec::new()
        }
    }
}

/// Give to `#RLV` and rename on wear.
#[derive(Debug)]
pub struct RlvSharePlugin;

impl Plugin for RlvSharePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PendingGives>()
            .init_resource::<RenameOnWear>()
            .init_resource::<RlvInventoryMirror>()
            .add_message::<RlvGiveAccepted>()
            .add_message::<RlvNotifyLine>()
            .add_systems(
                Update,
                (note_rlv_gives, file_rlv_gives, rename_rlv_items_on_wear)
                    .chain()
                    // The rules read the mirror, so it is rebuilt first.
                    .after(crate::rlv_outfit::publish_rlv_inventory),
            );
    }
}

#[cfg(test)]
mod tests;
