//! **Wear an outfit by its folder's name**: the Character Tests' Test Male and
//! Test Female (`handle_test_male` / `handle_test_female`), which wear the
//! folder `Male Shape & Outfit` / `Female Shape & Outfit` in place of the
//! current outfit — the reference's `LLAppearanceMgr::wearOutfitByName`.
//!
//! As in the reference:
//!
//! - the first folder of that name in the user's own inventory, outside the
//!   Trash, is worn, once its contents are fetched (`callAfterCategoryFetch`);
//! - failing that, the first one in the Library is worn **with a copy**
//!   (`wearInventoryCategory(cat, copy = true, append = false)`): its own
//!   items, not its sub-folders, are copied into a new folder of the same name
//!   and the copy is worn. Where the region has the `LibraryAPIv3` capability
//!   that is one AIS3 `COPY` into the Clothing folder
//!   (`AISAPI::CopyLibraryCategory`); elsewhere a folder is created — in the
//!   Gestures folder when the first item is a gesture, in Clothing otherwise,
//!   at the root when neither exists — and each item copied into it
//!   (`wearCategoryFinal`'s `LLCallAfterInventoryCopyMgr`);
//! - a name found nowhere is a warning in the log, not a notice;
//! - RLV refuses the whole wear while any attachment point or wearable layer
//!   is locked (`hasLockedAttachmentPoint(RLV_LOCK_ANY)` /
//!   `hasLockedWearableType(RLV_LOCK_ANY)`).
//!
//! The search is breadth-first (see
//! [`InventoryModel::folder_by_name_under`]) rather than the reference's hash
//! order, and only the folders the inventory already knows are searched, as
//! the reference searches only its loaded model.
//!
//! The reference also opens the outfit editor after a Library copy; this
//! viewer has none yet, so the copy is simply worn.

use std::collections::HashSet;

use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, CAP_LIBRARY_API_V3, Command, FolderState, FolderType, InventoryFolderKey,
    InventoryType, ItemInfo, OwnerKey, SlCommand, SlEvent, SlGrantedCapabilities, SlIdentity,
    SlSessionEvent, Uuid,
};

use crate::inventory::{InventoryModel, query_folder_page};
use crate::inventory_actions::{ActiveGestures, OutfitWearer, WornAttachments, replace_outfit};
use crate::world_api::rlv_gate::RlvGate;

/// The folder Test Male wears (`handle_test_male`).
pub const MALE_TEST_OUTFIT: &str = "Male Shape & Outfit";

/// The folder Test Female wears (`handle_test_female`).
pub const FEMALE_TEST_OUTFIT: &str = "Female Shape & Outfit";

/// How long a wear waits for the grid — a fetch, a created folder, the copied
/// items — before it gives up, in seconds.
pub const OUTFIT_WEAR_TIMEOUT_SECS: f32 = 60.0;

/// Wear the outfit folder named `name` in place of the current outfit.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct WearOutfitByName {
    /// The folder's name, matched exactly.
    pub name: String,
}

/// Where a wear by name has got to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    /// An own folder, worn once its whole subtree is fetched.
    FetchOwn(InventoryFolderKey),
    /// A Library folder whose items are fetched, to be copied one by one.
    FetchLibrary(InventoryFolderKey),
    /// The copy's folder asked for under the id `requested`; the items of
    /// `source` are copied into it once the grid has made it.
    AwaitFolder {
        /// The Library folder being copied.
        source: InventoryFolderKey,
        /// The id the folder's create asked for.
        requested: InventoryFolderKey,
    },
    /// An AIS3 copy into `destination` asked for: the copy is the first new
    /// folder of the outfit's name there.
    AwaitAisCopy {
        /// The folder the copy is made in.
        destination: InventoryFolderKey,
        /// The folders of the outfit's name held when the copy was asked
        /// for, which are not the copy.
        known: HashSet<InventoryFolderKey>,
    },
    /// The copy `folder`, worn once `expected` items are in it.
    AwaitItems {
        /// The copy.
        folder: InventoryFolderKey,
        /// How many items the copy will hold.
        expected: usize,
    },
}

/// A wear by name in flight.
#[derive(Debug, Clone, PartialEq)]
struct Pending {
    /// The outfit's name.
    name: String,
    /// Where it has got to.
    stage: Stage,
    /// When (`Time::elapsed_secs`) the current stage began.
    since: f32,
}

/// The wear by name in flight, if any. A second request replaces the first.
#[derive(Resource, Debug, Default)]
pub struct PendingOutfitWear(Option<Pending>);

/// What the wear asks about the inventory and the region, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OutfitWearFacts<'w, 's> {
    /// The inventory.
    model: Res<'w, InventoryModel>,
    /// The region's capabilities, for the AIS3 Library copy.
    granted: Option<Res<'w, SlGrantedCapabilities>>,
    /// The locks RLV holds.
    rlv: RlvGate<'w, 's>,
}

/// Where a wear starts: the folder to wear, or the Library folder to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// A folder of the user's own.
    Own(InventoryFolderKey),
    /// A Library folder, worn through a copy.
    Library(InventoryFolderKey),
}

/// The folder named `name` a wear by name starts from: the user's own first
/// (outside the Trash), then the Library's.
fn find_outfit(model: &InventoryModel, name: &str) -> Option<Found> {
    let trash = model.folder_by_type(FolderType::Trash);
    model
        .agent_root()
        .and_then(|root| model.folder_by_name_outside(root, name, trash))
        .map(Found::Own)
        .or_else(|| {
            model
                .library_root()
                .and_then(|root| model.folder_by_name_under(root, name))
                .map(Found::Library)
        })
}

/// The folder a copy is made in (`wearInventoryCategory`'s AIS3 parent): the
/// Clothing folder, or the root when there is none.
fn copy_destination(model: &InventoryModel) -> Option<InventoryFolderKey> {
    model
        .folder_by_type(FolderType::Clothing)
        .or_else(|| model.agent_root())
}

/// The folder an item-by-item copy is made in (`wearCategoryFinal`): the
/// Gestures folder when the first of `items` is a gesture, the Clothing folder
/// otherwise, and the root when that folder does not exist.
fn item_copy_destination(model: &InventoryModel, items: &[ItemInfo]) -> Option<InventoryFolderKey> {
    let preferred = match items.first() {
        Some(item) if item.inv_type == InventoryType::Gesture => FolderType::Gesture,
        _other => FolderType::Clothing,
    };
    model
        .folder_by_type(preferred)
        .or_else(|| model.agent_root())
}

/// Whether `folder`'s contents have been fetched.
fn is_loaded(model: &InventoryModel, folder: InventoryFolderKey) -> bool {
    model
        .folder_info(folder)
        .is_some_and(|info| matches!(info.state, FolderState::Loaded { .. }))
}

/// The copies of the Library `items` into `folder`, each owned by the
/// Library's owner (or by us, when an item names no agent).
fn copy_commands(
    items: &[ItemInfo],
    folder: InventoryFolderKey,
    own_agent: Option<AgentKey>,
) -> Vec<Command> {
    items
        .iter()
        .map(|item| {
            let owner = match item.owner {
                OwnerKey::Agent(agent) => agent,
                _other => own_agent.unwrap_or_else(|| AgentKey::from(Uuid::nil())),
            };
            Command::CopyInventoryItem {
                old_agent_id: owner,
                old_item_id: item.item_id,
                new_folder_id: folder,
                new_name: String::new(),
            }
        })
        .collect()
}

/// Take a request to wear an outfit by name: refuse it under an RLV lock,
/// find the folder, and start fetching or copying it.
pub(crate) fn start_outfit_wear(
    time: Res<Time>,
    mut requests: MessageReader<WearOutfitByName>,
    facts: OutfitWearFacts,
    mut pending: ResMut<PendingOutfitWear>,
    mut commands: MessageWriter<SlCommand>,
) {
    let now = time.elapsed_secs();
    for request in requests.read() {
        if !facts.rlv.allows_outfit_replace() {
            info!(
                outfit = request.name,
                "an RLV lock on an attachment point or a wearable layer keeps the outfit off"
            );
            continue;
        }
        let model = &facts.model;
        let Some(found) = find_outfit(model, &request.name) else {
            warn!(outfit = request.name, "couldn't find the outfit to wear");
            continue;
        };
        info!(outfit = request.name, ?found, "wearing an outfit by name");
        let stage = match found {
            Found::Own(folder) => {
                for sub in model.subtree_folders(folder) {
                    query_folder_page(sub, &mut commands);
                }
                Stage::FetchOwn(folder)
            }
            Found::Library(source)
                if facts
                    .granted
                    .as_ref()
                    .is_some_and(|granted| granted.grants(CAP_LIBRARY_API_V3)) =>
            {
                let Some(destination) = copy_destination(model) else {
                    warn!(
                        outfit = request.name,
                        "no folder of our own to copy the outfit into"
                    );
                    continue;
                };
                commands.write(SlCommand(Command::Ais3CopyLibraryFolder {
                    source,
                    destination,
                }));
                Stage::AwaitAisCopy {
                    destination,
                    known: model.folders_named(&request.name),
                }
            }
            Found::Library(source) => {
                query_folder_page(source, &mut commands);
                Stage::FetchLibrary(source)
            }
        };
        pending.0 = Some(Pending {
            name: request.name.clone(),
            stage,
            since: now,
        });
    }
}

/// What a wear in flight writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OutfitWearOut<'w> {
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// The new outfit's gestures, activated together.
    gesture_outfits: MessageWriter<'w, crate::intents::ActivateGesturesOfOutfit>,
}

/// What a wear in flight reads beside the inventory, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OutfitWearerFacts<'w> {
    /// The attachments worn now.
    worn: Res<'w, WornAttachments>,
    /// The gestures active now.
    gestures: Res<'w, ActiveGestures>,
    /// Who we are.
    identity: Option<Res<'w, SlIdentity>>,
}

/// Follow a wear in flight: the copy's folder as the grid makes it, the copied
/// items as they arrive, and the fetches; wear the folder once all of it is
/// here, or give up after [`OUTFIT_WEAR_TIMEOUT_SECS`].
pub(crate) fn advance_outfit_wear(
    time: Res<Time>,
    mut events: MessageReader<SlEvent>,
    model: Res<InventoryModel>,
    wearer: OutfitWearerFacts,
    mut pending: ResMut<PendingOutfitWear>,
    mut out: OutfitWearOut,
) {
    let now = time.elapsed_secs();
    let own_agent = wearer
        .identity
        .as_ref()
        .and_then(|identity| identity.agent_id);
    let Some(wear) = pending.0.as_mut() else {
        events.clear();
        return;
    };
    for event in events.read() {
        match (&mut wear.stage, &event.0) {
            (
                Stage::AwaitFolder { source, requested },
                SlSessionEvent::InventoryFolderCreated {
                    requested: created_for,
                    folder,
                },
            ) if created_for == requested => {
                let items = model.loaded_items_of(*source).to_vec();
                for command in copy_commands(&items, folder.folder_id, own_agent) {
                    out.commands.write(SlCommand(command));
                }
                query_folder_page(folder.folder_id, &mut out.commands);
                wear.stage = Stage::AwaitItems {
                    folder: folder.folder_id,
                    expected: items.len(),
                };
                wear.since = now;
            }
            (
                Stage::AwaitAisCopy { destination, known },
                SlSessionEvent::InventoryBulkUpdate { folders, items, .. },
            ) => {
                if let Some(copy) = folders.iter().find(|folder| {
                    folder.name == wear.name
                        && folder.parent_id == Some(*destination)
                        && !known.contains(&folder.folder_id)
                }) {
                    let copy = copy.folder_id;
                    let expected = items.iter().filter(|item| item.folder_id == copy).count();
                    query_folder_page(copy, &mut out.commands);
                    wear.stage = Stage::AwaitItems {
                        folder: copy,
                        expected,
                    };
                    wear.since = now;
                }
            }
            // A copied item arrived: read the copy's page again, so the model
            // counts it.
            (
                Stage::AwaitItems { folder, .. },
                SlSessionEvent::InventoryBulkUpdate { items, .. },
            ) if items.iter().any(|item| item.folder_id == *folder) => {
                query_folder_page(*folder, &mut out.commands);
            }
            (
                Stage::AwaitItems { folder, .. },
                SlSessionEvent::InventoryItemCreated { item, .. },
            ) if item.folder_id == *folder => {
                query_folder_page(*folder, &mut out.commands);
            }
            _other => {}
        }
    }
    let wear_now = match wear.stage {
        Stage::FetchOwn(folder) => model
            .subtree_folders(folder)
            .into_iter()
            .all(|sub| is_loaded(&model, sub))
            .then_some(folder),
        Stage::FetchLibrary(source) if is_loaded(&model, source) => {
            let items = model.loaded_items_of(source);
            let Some(parent) = item_copy_destination(&model, items) else {
                warn!(
                    outfit = wear.name,
                    "no folder of our own to copy the outfit into"
                );
                pending.0 = None;
                return;
            };
            let requested = InventoryFolderKey::from(Uuid::new_v4());
            out.commands
                .write(SlCommand(Command::CreateInventoryFolder {
                    folder_id: requested,
                    parent_id: parent,
                    folder_type: FolderType::None,
                    name: model
                        .folder_info(source)
                        .map_or_else(|| wear.name.clone(), |info| info.name.clone()),
                }));
            wear.stage = Stage::AwaitFolder { source, requested };
            wear.since = now;
            None
        }
        Stage::AwaitItems { folder, expected } => {
            (model.loaded_items_of(folder).len() >= expected).then_some(folder)
        }
        Stage::FetchLibrary(_) | Stage::AwaitFolder { .. } | Stage::AwaitAisCopy { .. } => None,
    };
    if let Some(folder) = wear_now {
        replace_outfit(
            &model,
            folder,
            OutfitWearer {
                worn_attachments: &wearer.worn.items,
                active_gestures: &wearer.gestures.items,
                own_agent,
            },
            &mut out.commands,
            &mut out.gesture_outfits,
        );
        pending.0 = None;
        return;
    }
    if now - wear.since > OUTFIT_WEAR_TIMEOUT_SECS {
        warn!(
            outfit = wear.name,
            stage = ?wear.stage,
            "gave up wearing the outfit: the grid did not answer in time"
        );
        pending.0 = None;
    }
}

/// The plugin for wearing an outfit by name.
#[derive(Debug, Default, Clone, Copy)]
pub struct WearOutfitByNamePlugin;

impl Plugin for WearOutfitByNamePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PendingOutfitWear>()
            .add_message::<WearOutfitByName>()
            .add_message::<SlCommand>()
            .add_message::<SlEvent>()
            .add_message::<crate::intents::ActivateGesturesOfOutfit>()
            .add_systems(Update, (start_outfit_wear, advance_outfit_wear).chain());
    }
}

#[cfg(test)]
mod tests;
