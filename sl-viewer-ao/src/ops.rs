//! Carrying the overrider's inventory changes out, in order.
//!
//! Every edit of a set — a new set, an animation added, a step moved, a set
//! removed — is a change to the `#AO` folder tree, which the runtime reads
//! back to know the sets. [`AoOps`] queues those changes as [`AoOp`]s and hands
//! them out one at a time. A folder's creation is the one step that has to
//! wait: Second Life's AIS3 mints a new folder's id itself, so the steps after
//! it, which name the folder by the key it was asked for under, are held until
//! the grid has said which folder it made, and are then handed out with the
//! real id in its place.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use sl_client_bevy::{InventoryFolderKey, InventoryKey};

/// One change to the inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AoOp {
    /// Make a folder, asked for under `folder`.
    CreateFolder {
        /// The key it is asked for under.
        folder: InventoryFolderKey,
        /// Where.
        parent: InventoryFolderKey,
        /// Its name.
        name: String,
    },
    /// Link an animation into a folder.
    Link {
        /// The folder.
        folder: InventoryFolderKey,
        /// The animation item linked to.
        target: InventoryKey,
        /// The link's name.
        name: String,
        /// The link's description: its place.
        description: String,
    },
    /// Rename a folder.
    RenameFolder {
        /// The folder.
        folder: InventoryFolderKey,
        /// Its new name.
        name: String,
    },
    /// Set an item's description (a link's place).
    Describe {
        /// The item.
        item: InventoryKey,
        /// The description.
        description: String,
    },
    /// Move an item into another folder.
    MoveItem {
        /// The item.
        item: InventoryKey,
        /// The folder.
        to: InventoryFolderKey,
    },
    /// Delete items for good (links, which cost nothing to remake).
    RemoveItems(Vec<InventoryKey>),
    /// Delete a folder and everything in it (`purgeFolder`).
    PurgeFolder(InventoryFolderKey),
}

/// The queued changes (see the module documentation).
#[derive(Debug, Default)]
pub struct AoOps {
    /// The steps still to go, in order.
    steps: VecDeque<AoOp>,
    /// The folders made so far, from the key each was asked for under to the
    /// key the grid gave it.
    resolved: HashMap<InventoryFolderKey, InventoryFolderKey>,
    /// The folder creation the next step waits for, by its asked-for key.
    waiting: Option<InventoryFolderKey>,
    /// How long the creation has been waited for.
    waited: Duration,
}

/// How long a folder's creation is waited for before the rest of the queue is
/// given up (and said so).
pub const FOLDER_CREATE_DEADLINE: Duration = Duration::from_secs(30);

impl AoOps {
    /// Queue changes after whatever is queued already.
    pub fn enqueue(&mut self, ops: impl IntoIterator<Item = AoOp>) {
        self.steps.extend(ops);
    }

    /// Whether nothing is queued or waited for.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.steps.is_empty() && self.waiting.is_none()
    }

    /// The grid made the folder asked for under `requested`: it is
    /// `created`. Returns whether a queued step waited for it.
    pub fn folder_created(
        &mut self,
        requested: InventoryFolderKey,
        created: InventoryFolderKey,
    ) -> bool {
        if self.waiting != Some(requested) {
            return false;
        }
        self.waiting = None;
        self.waited = Duration::ZERO;
        self.resolved.insert(requested, created);
        true
    }

    /// Count `elapsed` against the creation waited for; `true` when it ran
    /// past [`FOLDER_CREATE_DEADLINE`] and the queue was dropped.
    pub fn tick(&mut self, elapsed: Duration) -> bool {
        if self.waiting.is_none() {
            return false;
        }
        self.waited = self.waited.saturating_add(elapsed);
        if self.waited < FOLDER_CREATE_DEADLINE {
            return false;
        }
        self.steps.clear();
        self.waiting = None;
        self.waited = Duration::ZERO;
        self.resolved.clear();
        true
    }

    /// The real key of a folder a step names.
    fn resolve(&self, folder: InventoryFolderKey) -> InventoryFolderKey {
        self.resolved.get(&folder).copied().unwrap_or(folder)
    }

    /// The next step, its folders read with their real keys; `None` while a
    /// creation is waited for or when nothing is left. A folder creation
    /// handed out here is waited for before anything else.
    pub fn pop(&mut self) -> Option<AoOp> {
        if self.waiting.is_some() {
            return None;
        }
        let op = self.steps.pop_front()?;
        Some(match op {
            AoOp::CreateFolder {
                folder,
                parent,
                name,
            } => {
                self.waiting = Some(folder);
                AoOp::CreateFolder {
                    folder,
                    parent: self.resolve(parent),
                    name,
                }
            }
            AoOp::Link {
                folder,
                target,
                name,
                description,
            } => AoOp::Link {
                folder: self.resolve(folder),
                target,
                name,
                description,
            },
            AoOp::RenameFolder { folder, name } => AoOp::RenameFolder {
                folder: self.resolve(folder),
                name,
            },
            AoOp::MoveItem { item, to } => AoOp::MoveItem {
                item,
                to: self.resolve(to),
            },
            AoOp::PurgeFolder(folder) => AoOp::PurgeFolder(self.resolve(folder)),
            other @ (AoOp::Describe { .. } | AoOp::RemoveItems(_)) => other,
        })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    use super::*;

    /// Folder key `number`.
    fn folder(number: u128) -> InventoryFolderKey {
        InventoryFolderKey::from(Uuid::from_u128(number))
    }

    #[test]
    fn steps_after_a_creation_wait_for_the_real_folder() {
        let mut ops = AoOps::default();
        let target = InventoryKey::from(Uuid::from_u128(9));
        ops.enqueue([
            AoOp::CreateFolder {
                folder: folder(1),
                parent: folder(100),
                name: "Set".to_owned(),
            },
            AoOp::Link {
                folder: folder(1),
                target,
                name: "walk".to_owned(),
                description: "0".to_owned(),
            },
        ]);
        assert!(matches!(ops.pop(), Some(AoOp::CreateFolder { .. })));
        assert_eq!(ops.pop(), None);
        assert!(!ops.folder_created(folder(5), folder(6)));
        assert!(ops.folder_created(folder(1), folder(2)));
        assert_eq!(
            ops.pop(),
            Some(AoOp::Link {
                folder: folder(2),
                target,
                name: "walk".to_owned(),
                description: "0".to_owned(),
            })
        );
        assert!(ops.is_idle());
    }

    #[test]
    fn a_creation_never_answered_drops_the_queue() {
        let mut ops = AoOps::default();
        ops.enqueue([
            AoOp::CreateFolder {
                folder: folder(1),
                parent: folder(100),
                name: "Set".to_owned(),
            },
            AoOp::PurgeFolder(folder(1)),
        ]);
        let _created = ops.pop();
        assert!(!ops.tick(Duration::from_secs(10)));
        assert!(ops.tick(Duration::from_secs(25)));
        assert!(ops.is_idle());
    }
}
