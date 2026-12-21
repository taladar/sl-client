//! A hand-built inventory and outfit for the `#RLV` and force-wear tests.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::inventory::{RlvInventoryItem, RlvInventorySource, RlvItemKind};
use crate::locks::{RlvFolderLockSource, RlvLockSource, RlvWornAttachment};
use crate::query::{RlvAttachmentPoint, RlvWearableSlot};

/// The agent's inventory root.
pub(crate) const ROOT: Uuid = Uuid::from_u128(0x1000);

/// One folder of the fixture.
#[derive(Debug, Clone)]
struct Folder {
    /// The folder's parent; `None` for the root.
    parent: Option<Uuid>,
    /// Its name.
    name: String,
    /// Whether it is an outfit folder.
    outfit: bool,
}

/// An inventory, what is worn, and the lock sources' folders.
#[derive(Debug, Clone, Default)]
pub(crate) struct Inventory {
    /// Folders, in creation order (which is inventory order).
    folders: Vec<(Uuid, Folder)>,
    /// Items, in creation order.
    items: Vec<RlvInventoryItem>,
    /// Attachments, by point index.
    attachments: BTreeMap<u8, Vec<RlvWornAttachment>>,
    /// Worn wearables, by slot code.
    wearables: BTreeMap<u8, Vec<Uuid>>,
    /// Active gestures.
    gestures: Vec<Uuid>,
    /// What each lock source resolves to.
    lock_sources: Vec<(RlvFolderLockSource, Uuid)>,
}

impl Inventory {
    /// An inventory with only its root.
    pub(crate) fn new() -> Self {
        let mut inventory = Self::default();
        inventory.folders.push((
            ROOT,
            Folder {
                parent: None,
                name: "My Inventory".to_owned(),
                outfit: false,
            },
        ));
        inventory
    }

    /// Add a folder.
    pub(crate) fn folder(mut self, id: u128, parent: Uuid, name: &str) -> Self {
        self.folders.push((
            Uuid::from_u128(id),
            Folder {
                parent: Some(parent),
                name: name.to_owned(),
                outfit: false,
            },
        ));
        self
    }

    /// Add an outfit folder.
    pub(crate) fn outfit_folder(mut self, id: u128, parent: Uuid, name: &str) -> Self {
        self.folders.push((
            Uuid::from_u128(id),
            Folder {
                parent: Some(parent),
                name: name.to_owned(),
                outfit: true,
            },
        ));
        self
    }

    /// Add an item.
    pub(crate) fn with(mut self, item: RlvInventoryItem) -> Self {
        self.items.push(item);
        self
    }

    /// Add an object item.
    pub(crate) fn object(self, id: u128, parent: Uuid, name: &str) -> Self {
        self.with(RlvInventoryItem::new(
            Uuid::from_u128(id),
            parent,
            name,
            RlvItemKind::Object,
        ))
    }

    /// Add a clothing item.
    pub(crate) fn clothing(self, id: u128, parent: Uuid, name: &str, slot: &str) -> Self {
        let slot = RlvWearableSlot::from_name(slot).unwrap_or_else(|| unreachable_slot(slot));
        self.with(
            RlvInventoryItem::new(Uuid::from_u128(id), parent, name, RlvItemKind::Clothing)
                .on_slot(slot),
        )
    }

    /// Wear an attachment.
    pub(crate) fn attached(mut self, root: u128, point: &str, item: u128) -> Self {
        let point = RlvAttachmentPoint::from_name(point).unwrap_or_else(|| unreachable_slot(point));
        self.attachments
            .entry(point.index())
            .or_default()
            .push(RlvWornAttachment::new(
                Uuid::from_u128(root),
                point,
                Some(Uuid::from_u128(item)),
            ));
        self
    }

    /// Wear a wearable.
    pub(crate) fn worn(mut self, item: u128, slot: &str) -> Self {
        let slot = RlvWearableSlot::from_name(slot).unwrap_or_else(|| unreachable_slot(slot));
        self.wearables
            .entry(slot.code())
            .or_default()
            .push(Uuid::from_u128(item));
        self
    }

    /// Activate a gesture.
    pub(crate) fn active(mut self, item: u128) -> Self {
        self.gestures.push(Uuid::from_u128(item));
        self
    }

    /// Say what a lock source resolves to.
    pub(crate) fn resolves(mut self, source: RlvFolderLockSource, folder: u128) -> Self {
        self.lock_sources.push((source, Uuid::from_u128(folder)));
        self
    }

    /// One folder's record.
    fn folder_record(&self, id: Uuid) -> Option<&Folder> {
        self.folders
            .iter()
            .find(|(folder, _)| *folder == id)
            .map(|(_, record)| record)
    }
}

/// A fixture spelled a point or slot that does not exist; the test is wrong.
#[expect(
    clippy::panic,
    reason = "a misspelt fixture is a broken test, not a case"
)]
fn unreachable_slot(name: &str) -> ! {
    panic!("the fixture names no such point or slot: {name}")
}

impl RlvInventorySource for Inventory {
    fn inventory_root(&self) -> Option<Uuid> {
        Some(ROOT)
    }

    fn folder_name(&self, folder: Uuid) -> Option<String> {
        self.folder_record(folder).map(|record| record.name.clone())
    }

    fn folder_parent(&self, folder: Uuid) -> Option<Uuid> {
        self.folder_record(folder).and_then(|record| record.parent)
    }

    fn is_outfit_folder(&self, folder: Uuid) -> bool {
        self.folder_record(folder)
            .is_some_and(|record| record.outfit)
    }

    fn child_folders(&self, folder: Uuid) -> Vec<Uuid> {
        self.folders
            .iter()
            .filter(|(_, record)| record.parent == Some(folder))
            .map(|(id, _)| *id)
            .collect()
    }

    fn folder_items(&self, folder: Uuid) -> Vec<RlvInventoryItem> {
        self.items
            .iter()
            .filter(|item| item.parent == folder)
            .cloned()
            .collect()
    }

    fn item(&self, item: Uuid) -> Option<RlvInventoryItem> {
        self.items.iter().find(|record| record.id == item).cloned()
    }

    fn records_of(&self, item: Uuid) -> Vec<RlvInventoryItem> {
        self.items
            .iter()
            .filter(|record| record.target() == item)
            .cloned()
            .collect()
    }

    fn is_worn(&self, item: Uuid) -> bool {
        self.attachments
            .values()
            .flatten()
            .any(|attachment| attachment.item == Some(item))
            || self.wearables.values().flatten().any(|&worn| worn == item)
            || self.gestures.contains(&item)
    }
}

impl RlvLockSource for Inventory {
    fn attachments_at(&self, point: RlvAttachmentPoint) -> Vec<RlvWornAttachment> {
        self.attachments
            .get(&point.index())
            .cloned()
            .unwrap_or_default()
    }

    fn wearables_on(&self, slot: RlvWearableSlot) -> Vec<Uuid> {
        self.wearables
            .get(&slot.code())
            .cloned()
            .unwrap_or_default()
    }

    fn can_add_wearable(&self, slot: RlvWearableSlot) -> bool {
        self.wearables_on(slot).len() < 5
    }

    fn inventory_root(&self) -> Uuid {
        ROOT
    }

    fn folder_parent(&self, folder: Uuid) -> Option<Uuid> {
        RlvInventorySource::folder_parent(self, folder)
    }

    fn folder_name(&self, folder: Uuid) -> Option<String> {
        RlvInventorySource::folder_name(self, folder)
    }

    fn item_name(&self, item: Uuid) -> Option<String> {
        self.item(item).map(|record| record.name)
    }

    fn item_folders(&self, item: Uuid) -> Vec<Uuid> {
        self.records_of(item)
            .into_iter()
            .map(|record| record.parent)
            .collect()
    }

    fn lock_source_folders(&self, source: &RlvFolderLockSource) -> Vec<Uuid> {
        self.lock_sources
            .iter()
            .filter(|(candidate, _)| candidate == source)
            .map(|(_, folder)| *folder)
            .collect()
    }
}
