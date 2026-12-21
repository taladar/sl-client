//! What the avatar wears, and the facts a consumer hands the engine so it can
//! answer the inventory and outfit questions and plan a forced outfit change.
//!
//! The lock model ([`RlvLockSource`]), the shared-folder model
//! ([`RlvInventorySource`]) and the query answers ([`RlvQuerySource`]) all ask
//! the same few things — what is on each point and layer, where it came from,
//! what the `#RLV` tree holds. A consumer that knows its inventory and its
//! outfit should not have to answer each of them three times, so this module
//! does it once: describe the outfit as an [`RlvOutfit`], the inventory as any
//! [`RlvInventorySource`], and [`RlvWornInventory`] answers the lock and
//! inventory questions from the two; add the few facts about the agent only
//! the consumer has and [`RlvFacts`] answers every query.

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::inventory::{
    RlvInventoryItem, RlvInventorySource, RlvSharedInventory, RlvSharedSettings,
};
use crate::locks::{RlvFolderLockSource, RlvLockSource, RlvLocks, RlvWornAttachment};
use crate::query::{
    RlvAttachmentPoint, RlvFolderWear, RlvPathTarget, RlvQuerySource, RlvWearableSlot,
};

/// The most clothing layers an avatar wears at once, all slots together
/// (`LLWearableData::MAX_CLOTHING_LAYERS`).
pub const MAX_CLOTHING_LAYERS: usize = 60;

/// The physics slot's wire code, which takes one layer only (`WT_PHYSICS`).
const PHYSICS_SLOT: u8 = 15;

/// What the avatar has on: attachments by point, wearables by slot, and the
/// active gestures.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RlvOutfit {
    /// The attachments, by point index.
    attachments: BTreeMap<u8, Vec<RlvWornAttachment>>,
    /// The wearables, by slot code, in wear order.
    wearables: BTreeMap<u8, Vec<Uuid>>,
    /// The active gestures.
    gestures: BTreeSet<Uuid>,
}

impl RlvOutfit {
    /// An avatar wearing nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a worn attachment.
    pub fn attach(&mut self, attachment: RlvWornAttachment) {
        self.attachments
            .entry(attachment.point.index())
            .or_default()
            .push(attachment);
    }

    /// Add a wearable worn on `slot`, after what is already there.
    pub fn wear(&mut self, slot: RlvWearableSlot, item: Uuid) {
        let worn = self.wearables.entry(slot.code()).or_default();
        if !worn.contains(&item) {
            worn.push(item);
        }
    }

    /// Add an active gesture.
    pub fn activate_gesture(&mut self, item: Uuid) {
        self.gestures.insert(item);
    }

    /// Every worn attachment, by point.
    pub fn attachments(&self) -> impl Iterator<Item = &RlvWornAttachment> {
        self.attachments.values().flatten()
    }

    /// The attachment whose root object is `root`, if it is worn.
    #[must_use]
    pub fn attachment(&self, root: Uuid) -> Option<&RlvWornAttachment> {
        self.attachments()
            .find(|attachment| attachment.root == root)
    }

    /// The attachment worn from `item`, if it is worn.
    #[must_use]
    pub fn attachment_of_item(&self, item: Uuid) -> Option<&RlvWornAttachment> {
        self.attachments()
            .find(|attachment| attachment.item == Some(item))
    }

    /// The attachments on `point`.
    #[must_use]
    pub fn attachments_on(&self, point: RlvAttachmentPoint) -> &[RlvWornAttachment] {
        self.attachments
            .get(&point.index())
            .map_or(&[], Vec::as_slice)
    }

    /// The wearables on `slot`, by item, in wear order.
    #[must_use]
    pub fn wearables_on(&self, slot: RlvWearableSlot) -> &[Uuid] {
        self.wearables.get(&slot.code()).map_or(&[], Vec::as_slice)
    }

    /// Whether `item` is worn — attached, worn as a wearable, or active as a
    /// gesture.
    #[must_use]
    pub fn is_worn(&self, item: Uuid) -> bool {
        self.attachment_of_item(item).is_some()
            || self.wearables.values().flatten().any(|&worn| worn == item)
            || self.gestures.contains(&item)
    }

    /// How many clothing layers are worn, all slots together.
    fn clothing_layers(&self) -> usize {
        self.wearables
            .iter()
            .filter(|&(&code, _)| {
                RlvWearableSlot::from_code(code).is_some_and(|slot| !slot.is_body_part())
            })
            .map(|(_, items)| items.len())
            .sum()
    }
}

/// An inventory and an outfit together: the [`RlvLockSource`] and
/// [`RlvInventorySource`] the lock model and the force-wear planner read.
#[derive(Debug)]
pub struct RlvWornInventory<'facts, S: ?Sized> {
    /// The inventory.
    inventory: &'facts S,
    /// What is worn.
    outfit: &'facts RlvOutfit,
    /// How shared folders are read.
    settings: &'facts RlvSharedSettings,
}

impl<S: ?Sized> Clone for RlvWornInventory<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: ?Sized> Copy for RlvWornInventory<'_, S> {}

impl<'facts, S: RlvInventorySource + ?Sized> RlvWornInventory<'facts, S> {
    /// `outfit`, worn from `inventory`.
    #[must_use]
    pub const fn new(
        inventory: &'facts S,
        outfit: &'facts RlvOutfit,
        settings: &'facts RlvSharedSettings,
    ) -> Self {
        Self {
            inventory,
            outfit,
            settings,
        }
    }

    /// What is worn.
    #[must_use]
    pub const fn outfit(&self) -> &'facts RlvOutfit {
        self.outfit
    }

    /// How shared folders are read.
    #[must_use]
    pub const fn settings(&self) -> &'facts RlvSharedSettings {
        self.settings
    }

    /// The shared folders, read through this view (so an item counts as worn
    /// when the outfit wears it).
    #[must_use]
    pub const fn shared(&self) -> RlvSharedInventory<'_, Self> {
        RlvSharedInventory::new(self, self.settings)
    }

    /// The items `target` names, with `issuer` standing in for
    /// [`RlvPathTarget::Issuer`] (`RlvCommandOptionGetPath`,
    /// `rlvhelper.cpp:1040`).
    #[must_use]
    pub fn items_of(&self, target: RlvPathTarget, issuer: Uuid) -> Vec<Uuid> {
        match target {
            RlvPathTarget::Issuer => self
                .outfit
                .attachment(issuer)
                .and_then(|attachment| attachment.item)
                .into_iter()
                .collect(),
            RlvPathTarget::Attachment(root) => self
                .outfit
                .attachment(root)
                .and_then(|attachment| attachment.item)
                .into_iter()
                .collect(),
            RlvPathTarget::Point(point) => self
                .outfit
                .attachments_on(point)
                .iter()
                .filter_map(|attachment| attachment.item)
                .collect(),
            RlvPathTarget::Slot(slot) => self.outfit.wearables_on(slot).to_vec(),
        }
    }
}

impl<S: RlvInventorySource + ?Sized> RlvInventorySource for RlvWornInventory<'_, S> {
    fn inventory_root(&self) -> Option<Uuid> {
        self.inventory.inventory_root()
    }

    fn folder_name(&self, folder: Uuid) -> Option<String> {
        self.inventory.folder_name(folder)
    }

    fn folder_parent(&self, folder: Uuid) -> Option<Uuid> {
        self.inventory.folder_parent(folder)
    }

    fn is_outfit_folder(&self, folder: Uuid) -> bool {
        self.inventory.is_outfit_folder(folder)
    }

    fn child_folders(&self, folder: Uuid) -> Vec<Uuid> {
        self.inventory.child_folders(folder)
    }

    fn folder_items(&self, folder: Uuid) -> Vec<RlvInventoryItem> {
        self.inventory.folder_items(folder)
    }

    fn item(&self, item: Uuid) -> Option<RlvInventoryItem> {
        self.inventory.item(item)
    }

    fn records_of(&self, item: Uuid) -> Vec<RlvInventoryItem> {
        self.inventory.records_of(item)
    }

    fn is_worn(&self, item: Uuid) -> bool {
        self.outfit.is_worn(item) || self.inventory.is_worn(item)
    }
}

impl<S: RlvInventorySource + ?Sized> RlvLockSource for RlvWornInventory<'_, S> {
    fn attachments_at(&self, point: RlvAttachmentPoint) -> Vec<RlvWornAttachment> {
        self.outfit.attachments_on(point).to_vec()
    }

    fn wearables_on(&self, slot: RlvWearableSlot) -> Vec<Uuid> {
        self.outfit.wearables_on(slot).to_vec()
    }

    /// `LLWearableData::canAddWearable`: one body part of each kind, one
    /// physics layer, and sixty clothing layers in all.
    fn can_add_wearable(&self, slot: RlvWearableSlot) -> bool {
        if slot.is_body_part() || slot.code() == PHYSICS_SLOT {
            self.outfit.wearables_on(slot).is_empty()
        } else {
            self.outfit.clothing_layers() < MAX_CLOTHING_LAYERS
        }
    }

    fn inventory_root(&self) -> Uuid {
        self.inventory.inventory_root().unwrap_or_else(Uuid::nil)
    }

    fn folder_parent(&self, folder: Uuid) -> Option<Uuid> {
        self.inventory.folder_parent(folder)
    }

    fn folder_name(&self, folder: Uuid) -> Option<String> {
        self.inventory.folder_name(folder)
    }

    fn item_name(&self, item: Uuid) -> Option<String> {
        self.inventory.item(item).map(|record| record.name)
    }

    fn legacy_naming(&self) -> bool {
        self.settings.legacy_naming
    }

    fn item_folders(&self, item: Uuid) -> Vec<Uuid> {
        let mut folders: Vec<Uuid> = self
            .inventory
            .records_of(item)
            .into_iter()
            .map(|record| record.parent)
            .collect();
        folders.sort_unstable();
        folders.dedup();
        folders
    }

    /// `RlvFolderLocks::getLockedFolders`, `rlvlocks.cpp:982`.
    fn lock_source_folders(&self, source: &RlvFolderLockSource) -> Vec<Uuid> {
        let shared = self.shared();
        match source {
            // The folder the issuing object was worn from — itself, not its
            // folded parent — if it is a shared one.
            RlvFolderLockSource::Attachment(object) => self
                .outfit
                .attachment(*object)
                .and_then(|attachment| attachment.item)
                .and_then(|item| self.inventory.item(item))
                .map(|item| item.parent)
                .filter(|&folder| shared.is_shared_folder(folder))
                .into_iter()
                .collect(),
            RlvFolderLockSource::AttachmentPoint(point) => {
                shared.folders_of_items(&self.items_of(RlvPathTarget::Point(*point), Uuid::nil()))
            }
            RlvFolderLockSource::WearableType(slot) => {
                shared.folders_of_items(&self.items_of(RlvPathTarget::Slot(*slot), Uuid::nil()))
            }
            RlvFolderLockSource::SharedPath(path) => {
                shared.folder_at(path, true).into_iter().collect()
            }
            RlvFolderLockSource::RootFolder => {
                self.inventory.inventory_root().into_iter().collect()
            }
        }
    }
}

/// The facts about the agent only the consumer knows, beside what it wears.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct RlvAgentFacts {
    /// The agent's own id.
    pub agent: Uuid,
    /// `RLVaHideLockedAttachments`.
    pub hide_locked_attachments: bool,
    /// `RLVaHideLockedLayers`.
    pub hide_locked_layers: bool,
    /// The root object the agent sits on.
    pub sit_target: Option<Uuid>,
    /// The active group's name.
    pub active_group: Option<String>,
    /// The hover offset, in metres.
    pub hover_height: Option<f32>,
    /// How far the camera is from the avatar, in metres.
    pub camera_avatar_distance: Option<f32>,
    /// The camera's field of view, in radians.
    pub camera_field_of_view: Option<f32>,
}

impl RlvAgentFacts {
    /// The facts of `agent`, with nothing else known.
    #[must_use]
    pub fn of(agent: Uuid) -> Self {
        Self {
            agent,
            ..Self::default()
        }
    }
}

/// Everything a query is answered from: the worn inventory, the locks in
/// force, and the agent's own facts.
#[derive(Debug)]
pub struct RlvFacts<'facts, S: ?Sized> {
    /// The inventory and outfit.
    worn: RlvWornInventory<'facts, S>,
    /// The locks in force.
    locks: &'facts RlvLocks,
    /// The agent's facts.
    agent: &'facts RlvAgentFacts,
}

impl<'facts, S: RlvInventorySource + ?Sized> RlvFacts<'facts, S> {
    /// The facts of `worn` under `locks`, for the agent `agent` describes.
    #[must_use]
    pub const fn new(
        worn: RlvWornInventory<'facts, S>,
        locks: &'facts RlvLocks,
        agent: &'facts RlvAgentFacts,
    ) -> Self {
        Self { worn, locks, agent }
    }
}

/// A count as the `u32` a query reports.
fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

impl<S: RlvInventorySource + ?Sized> RlvQuerySource for RlvFacts<'_, S> {
    fn agent(&self) -> Uuid {
        self.agent.agent
    }

    fn attachment_count(&self, point: RlvAttachmentPoint) -> u32 {
        count(self.worn.outfit.attachments_on(point).len())
    }

    fn can_attach(&self, point: RlvAttachmentPoint) -> bool {
        !self.locks.can_attach(point, &self.worn).is_locked()
    }

    fn can_detach(&self, point: RlvAttachmentPoint, except: Option<Uuid>) -> bool {
        self.locks.can_detach(point, except, &self.worn)
    }

    fn wearable_count(&self, slot: RlvWearableSlot) -> u32 {
        count(self.worn.outfit.wearables_on(slot).len())
    }

    fn can_wear(&self, slot: RlvWearableSlot) -> bool {
        !self.locks.can_wear(slot, &self.worn).is_locked()
    }

    fn can_remove(&self, slot: RlvWearableSlot, except: Option<Uuid>) -> bool {
        self.locks.can_remove(slot, except, &self.worn)
    }

    fn hide_locked_attachments(&self) -> bool {
        self.agent.hide_locked_attachments
    }

    fn hide_locked_layers(&self) -> bool {
        self.agent.hide_locked_layers
    }

    fn sit_target(&self) -> Option<Uuid> {
        self.agent.sit_target
    }

    fn active_group(&self) -> Option<String> {
        self.agent.active_group.clone()
    }

    fn hover_height(&self) -> Option<f32> {
        self.agent.hover_height
    }

    fn camera_avatar_distance(&self) -> Option<f32> {
        self.agent.camera_avatar_distance
    }

    fn camera_field_of_view(&self) -> Option<f32> {
        self.agent.camera_field_of_view
    }

    fn has_shared_root(&self) -> bool {
        self.worn.shared().shared_root().is_some()
    }

    fn shared_folder_children(&self, path: &str) -> Option<Vec<String>> {
        self.worn.shared().listed_children(path)
    }

    fn shared_folder_wear(&self, path: &str) -> Option<RlvFolderWear> {
        self.worn.shared().wear_info(path)
    }

    fn find_shared_folders(&self, criteria: &str) -> Vec<String> {
        self.worn.shared().find_folders(criteria)
    }

    fn shared_paths_of(&self, target: RlvPathTarget, issuer: Uuid) -> Vec<String> {
        self.worn
            .shared()
            .paths_of_items(&self.worn.items_of(target, issuer))
    }
}

#[cfg(test)]
mod tests;
