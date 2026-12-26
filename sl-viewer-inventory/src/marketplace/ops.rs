//! Carrying out a listing's planned changes, in order.
//!
//! A [`PlanStep`] list is what the validation, a move into the listings or a
//! menu action decided; [`MarketOps`] carries it out against the grid one step
//! at a time. The only step that has to wait is a folder's creation: Second
//! Life's AIS3 mints a new folder's id itself, so the steps after it, which
//! name the folder by the key it was asked for under, are held until the grid
//! has said which folder it made ([`sl_client_bevy::SlSessionEvent::InventoryFolderCreated`]),
//! and then read with the real id in its place.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use bevy::prelude::*;
use sl_client_bevy::InventoryFolderKey;

use super::validate::PlanStep;

/// The planned changes waiting to be carried out (see the module
/// documentation).
#[derive(Resource, Debug, Default)]
pub(crate) struct MarketOps {
    /// The steps still to go, in order.
    steps: VecDeque<PlanStep>,
    /// The folders made so far, from the key each was asked for under to the
    /// key the grid gave it.
    resolved: HashMap<InventoryFolderKey, InventoryFolderKey>,
    /// The folder creation the next step waits for, by its asked-for key.
    waiting: Option<InventoryFolderKey>,
    /// How long the creation has been waited for.
    waited: Duration,
}

/// How long a folder's creation is waited for before the plan is given up
/// (and said so), so a lost reply never leaves a listing half rearranged and
/// the consistency checks held off for good.
pub(crate) const FOLDER_CREATE_DEADLINE: Duration = Duration::from_secs(30);

impl MarketOps {
    /// Queue a plan after whatever is queued already.
    pub(crate) fn enqueue(&mut self, plan: impl IntoIterator<Item = PlanStep>) {
        self.steps.extend(plan);
    }

    /// Whether nothing is queued or waited for.
    pub(crate) fn is_idle(&self) -> bool {
        self.steps.is_empty() && self.waiting.is_none()
    }

    /// The grid made the folder asked for under `requested`: it is `created`.
    /// Returns whether a planned step waited for it.
    pub(crate) fn folder_created(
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

    /// Count `elapsed` against the folder creation waited for. Returns whether
    /// the wait ran past [`FOLDER_CREATE_DEADLINE`], in which case the rest of
    /// the plan, which needs that folder, is dropped.
    pub(crate) fn tick(&mut self, elapsed: Duration) -> bool {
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

    /// The next step to carry out, its folders read with their real keys;
    /// `None` while a creation is waited for or when nothing is left. A folder
    /// creation handed out here is waited for before anything else.
    pub(crate) fn next(&mut self) -> Option<PlanStep> {
        if self.waiting.is_some() {
            return None;
        }
        let step = self.steps.pop_front()?;
        let step = match step {
            PlanStep::CreateFolder {
                folder,
                parent,
                folder_type,
                name,
            } => {
                self.waiting = Some(folder);
                PlanStep::CreateFolder {
                    folder,
                    parent: self.resolve(parent),
                    folder_type,
                    name,
                }
            }
            PlanStep::MoveItem { item, to } => PlanStep::MoveItem {
                item,
                to: self.resolve(to),
            },
            PlanStep::CopyItem { item, to } => PlanStep::CopyItem {
                item,
                to: self.resolve(to),
            },
            PlanStep::MoveFolder { folder, to } => PlanStep::MoveFolder {
                folder: self.resolve(folder),
                to: self.resolve(to),
            },
            PlanStep::CopyFolder {
                folder,
                to,
                move_no_copy,
            } => PlanStep::CopyFolder {
                folder: self.resolve(folder),
                to: self.resolve(to),
                move_no_copy,
            },
            PlanStep::TrashFolder(folder) => PlanStep::TrashFolder(self.resolve(folder)),
            PlanStep::CreateListing {
                folder,
                name,
                version,
                count,
            } => PlanStep::CreateListing {
                folder: self.resolve(folder),
                name,
                version: version.map(|version| self.resolve(version)),
                count,
            },
            PlanStep::ActivateListing {
                listing,
                activate,
                count,
            } => PlanStep::ActivateListing {
                listing: self.resolve(listing),
                activate,
                count,
            },
            PlanStep::SetVersionFolder {
                listing,
                version,
                count,
            } => PlanStep::SetVersionFolder {
                listing: self.resolve(listing),
                version: version.map(|version| self.resolve(version)),
                count,
            },
        };
        if self.is_idle() {
            self.resolved.clear();
        }
        Some(step)
    }
}
