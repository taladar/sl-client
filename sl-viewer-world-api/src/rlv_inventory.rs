//! The inventory as the RLV shared-folder rules read it.
//!
//! `@getinvworn`, `@findfolder`, `@attach:<path>=force` and the folder locks
//! all read the agent's inventory — the `#RLV` folder above all — and what is
//! worn from it. The inventory model lives in the inventory crate, a tier above
//! the RLV engine, so the inventory publishes the part the rules read into
//! [`RlvInventoryMirror`] whenever it changes (the same seam
//! [`RlvLibraryEnvironments`](crate::rlv::RlvLibraryEnvironments) uses), and
//! the engine answers from the copy. What the engine decides to put on or take
//! off goes back the other way as an [`RlvOutfitRequest`], which the inventory
//! carries out with its own wear paths, Current Outfit Folder links included.
//!
//! What is attached is not in the copy: that is the object mirror's to say,
//! and the engine reads it there, so a detach is seen the frame it happens
//! rather than the next time the inventory changes.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, Uuid};
use sl_rlv::RlvWornAttachment;
/// The engine's vocabulary for inventory and outfit, re-exported so the
/// inventory crate can fill the mirror and carry out a change without depending
/// on the language crate behind it.
#[expect(
    clippy::module_name_repetitions,
    reason = "the engine's own names, re-exported unchanged; they repeat this module's name only \
              by coincidence of the `Rlv` prefix"
)]
pub use sl_rlv::{
    RlvAttachRequest, RlvAttachmentPoint, RlvGivePlan, RlvInventoryItem, RlvInventorySource,
    RlvItemKind, RlvOutfit, RlvOutfitChange, RlvRenameOnWear, RlvSharedInventory, RlvWearableSlot,
    SHARED_ROOT_FOLDER, is_give_to_rlv_offer, offered_name_for_notice, plan_give_to_rlv,
    plan_rename_on_wear,
};

use crate::{AvatarState, ObjectState};

/// One folder of the mirror.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MirrorFolder {
    /// Its parent; `None` for the inventory root.
    parent: Option<Uuid>,
    /// Its name.
    name: String,
    /// Whether it is an outfit folder (`FT_OUTFIT`).
    outfit: bool,
    /// Its child folders, in the inventory's order.
    children: Vec<Uuid>,
    /// The items in it the mirror holds, in the inventory's order.
    items: Vec<Uuid>,
}

/// The part of the agent's inventory the RLV rules read.
///
/// Every folder of the agent's own tree is here (names and structure are all
/// `@findfolder` and the folder locks need, and they are cheap), but only the
/// items the rules can ask about: everything under `#RLV`, everything in a
/// folder a `#RLV` folder link points at, and every item that is worn — a worn
/// item's name and folder decide whether it is `nostrip`.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::module_name_repetitions,
    reason = "the RLV engine's name for the inventory it reads, used crate-wide"
)]
pub struct RlvInventoryMirror {
    /// The agent's inventory root, once the skeleton is in.
    root: Option<Uuid>,
    /// Every folder, by id.
    folders: HashMap<Uuid, MirrorFolder>,
    /// The items held, by id.
    items: HashMap<Uuid, RlvInventoryItem>,
    /// The worn wearables and active gestures. No attachments: see the module
    /// documentation.
    outfit: RlvOutfit,
    /// Every item id the inventory holds, held or not — what the re-attach
    /// watchdog asks before putting a locked attachment back: one that was
    /// deleted is not retried for ever.
    present: HashSet<Uuid>,
}

impl RlvInventoryMirror {
    /// An empty mirror of an inventory rooted at `root`.
    #[must_use]
    pub fn new(root: Uuid) -> Self {
        let mut mirror = Self {
            root: Some(root),
            ..Self::default()
        };
        mirror.folders.insert(
            root,
            MirrorFolder {
                parent: None,
                name: String::new(),
                outfit: false,
                children: Vec::new(),
                items: Vec::new(),
            },
        );
        mirror
    }

    /// Add a folder under `parent`, after its existing children. A folder
    /// whose parent is not in the mirror yet is kept, and listed under the
    /// parent once that arrives — add parents first to keep the order.
    pub fn add_folder(&mut self, id: Uuid, parent: Uuid, name: &str, outfit: bool) {
        if let Some(parent) = self.folders.get_mut(&parent) {
            parent.children.push(id);
        }
        self.folders.insert(
            id,
            MirrorFolder {
                parent: Some(parent),
                name: name.to_owned(),
                outfit,
                children: Vec::new(),
                items: Vec::new(),
            },
        );
    }

    /// Add an item, after the existing items of its folder. Adding one twice
    /// keeps the first.
    pub fn add_item(&mut self, item: RlvInventoryItem) {
        if self.items.contains_key(&item.id) {
            return;
        }
        if let Some(folder) = self.folders.get_mut(&item.parent) {
            folder.items.push(item.id);
        }
        self.items.insert(item.id, item);
    }

    /// Record that the inventory holds `item`, whether or not the mirror holds
    /// its record.
    pub fn note_present(&mut self, item: Uuid) {
        let _new = self.present.insert(item);
    }

    /// Whether the inventory holds `item`.
    #[must_use]
    pub fn is_present(&self, item: Uuid) -> bool {
        self.items.contains_key(&item) || self.present.contains(&item)
    }

    /// Record that `item` is worn on `slot`, after what is already there.
    pub fn wear(&mut self, slot: RlvWearableSlot, item: Uuid) {
        self.outfit.wear(slot, item);
    }

    /// Record that the gesture `item` is active.
    pub fn activate_gesture(&mut self, item: Uuid) {
        self.outfit.activate_gesture(item);
    }

    /// The worn wearables and active gestures, for the attachments to be added
    /// to.
    #[must_use]
    pub const fn outfit(&self) -> &RlvOutfit {
        &self.outfit
    }
}

impl RlvInventorySource for RlvInventoryMirror {
    fn inventory_root(&self) -> Option<Uuid> {
        self.root
    }

    fn folder_name(&self, folder: Uuid) -> Option<String> {
        self.folders.get(&folder).map(|record| record.name.clone())
    }

    fn folder_parent(&self, folder: Uuid) -> Option<Uuid> {
        self.folders.get(&folder).and_then(|record| record.parent)
    }

    fn is_outfit_folder(&self, folder: Uuid) -> bool {
        self.folders
            .get(&folder)
            .is_some_and(|record| record.outfit)
    }

    fn child_folders(&self, folder: Uuid) -> Vec<Uuid> {
        self.folders
            .get(&folder)
            .map(|record| record.children.clone())
            .unwrap_or_default()
    }

    fn folder_items(&self, folder: Uuid) -> Vec<RlvInventoryItem> {
        self.folders
            .get(&folder)
            .map(|record| {
                record
                    .items
                    .iter()
                    .filter_map(|item| self.items.get(item).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn item(&self, item: Uuid) -> Option<RlvInventoryItem> {
        self.items.get(&item).cloned()
    }

    fn records_of(&self, item: Uuid) -> Vec<RlvInventoryItem> {
        let mut records: Vec<RlvInventoryItem> = self
            .items
            .values()
            .filter(|record| record.target() == item)
            .cloned()
            .collect();
        records.sort_by_key(|record| record.id);
        records
    }

    /// Worn as a body part or clothing, or active as a gesture. Attachments are
    /// the object mirror's to answer, not this copy's.
    fn is_worn(&self, item: Uuid) -> bool {
        self.outfit.is_worn(item)
    }
}

/// An outfit change the RLV engine decided on, for the inventory to carry out
/// with its own wear paths.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct RlvOutfitRequest(pub RlvOutfitChange);

/// A line for the `@notify` subscribers that no command produced: what
/// became of an inventory offer an object made (`accepted_in_rlv inv_offer
/// <path>`, `accepted_in_inv inv_offer <name>`, `declined inv_offer <name>`).
///
/// The surfaces that see it happen — the offer card, the inventory — sit
/// beside the RLV intake rather than under it, so they write this and the
/// intake hands it to the engine
/// ([`RlvState::notify_subscribers`](sl_rlv::RlvState::notify_subscribers)).
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct RlvNotifyLine(pub String);

/// What `agent` has on: the mirror's wearables and gestures, and every
/// attachment root hanging off the agent's avatar in the object mirror —
/// temporary ones too, which no folder lock reaches.
#[must_use]
pub fn own_outfit(
    mirror: &RlvInventoryMirror,
    objects: &ObjectState,
    avatars: &AvatarState,
    agent: AgentKey,
) -> RlvOutfit {
    let mut outfit = mirror.outfit().clone();
    for tracked in objects.objects().values() {
        let Some(point) = tracked
            .attachment_point
            .and_then(RlvAttachmentPoint::from_index)
        else {
            continue;
        };
        if avatars.agent_of(tracked.parent) != Some(agent) {
            continue;
        }
        let root = tracked.full_key.uuid();
        let attachment = match tracked.attachment_item {
            Some(item) if item != root => RlvWornAttachment::new(root, point, Some(item)),
            _temporary => RlvWornAttachment::new(root, point, None).temporary(),
        };
        outfit.attach(attachment);
    }
    outfit
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;
    use sl_rlv::{RlvInventoryItem, RlvInventorySource as _, RlvItemKind, RlvWearableSlot};

    use super::RlvInventoryMirror;

    #[test]
    fn the_mirror_keeps_inventory_order_and_answers_wear() {
        let root = Uuid::from_u128(1);
        let (rlv, outfit) = (Uuid::from_u128(2), Uuid::from_u128(3));
        let (shirt, link) = (Uuid::from_u128(4), Uuid::from_u128(5));
        let mut mirror = RlvInventoryMirror::new(root);
        mirror.add_folder(rlv, root, "#RLV", false);
        mirror.add_folder(outfit, rlv, "Outfit", false);
        mirror.add_item(RlvInventoryItem::new(
            shirt,
            outfit,
            "Shirt",
            RlvItemKind::Clothing,
        ));
        mirror.add_item(
            RlvInventoryItem::new(link, outfit, "Shirt", RlvItemKind::Clothing).linking(shirt),
        );
        let slot = RlvWearableSlot::from_name("shirt");
        if let Some(slot) = slot {
            mirror.wear(slot, shirt);
        }
        assert_eq!(mirror.child_folders(root), vec![rlv]);
        assert_eq!(mirror.folder_parent(outfit), Some(rlv));
        assert_eq!(
            mirror
                .folder_items(outfit)
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            vec![shirt, link]
        );
        assert!(mirror.is_worn(shirt));
        assert_eq!(mirror.records_of(shirt).len(), 2);
    }
}
