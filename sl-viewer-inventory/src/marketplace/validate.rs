//! Checking, and fixing, how a listing is laid out.
//!
//! The reference's `validate_marketplacelistings` walks a folder of the
//! Marketplace Listings tree and reports what is wrong with it: a version
//! folder too big or holding something unsellable, a stock folder outside a
//! version folder, no-copy items loose among copyable ones, a stock folder
//! holding a mix. With `fix_hierarchy` it also **rearranges** the listing so
//! that it validates: it wraps loose items in a new version folder, sorts
//! no-copy items into one stock folder per kind, nests a misplaced stock folder
//! one level deeper, and removes the folders it emptied.
//!
//! [`validate`] does the same over a [`MarketTree`]. It applies each change to
//! the snapshot as it decides it, so the rules that follow read the rearranged
//! listing, and it records the change as a [`PlanStep`] for
//! [`super::ops::MarketOps`] to carry out on the real inventory in order. The
//! report is a list of [`Finding`]s, each one line of the reference's
//! validation window.

use std::collections::{BTreeMap, HashSet};

use sl_client_bevy::{FolderType, InventoryFolderKey, InventoryKey};

use super::tree::{MarketNode, MarketTree, Refusal, StockCount};

/// How serious a finding is (the reference's `LLError` levels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    /// A folder that is fine, named so the report reads as a tree.
    Info,
    /// Something the validation fixed, or that will not stop the listing.
    Warning,
    /// Something that stops the listing.
    Error,
}

/// What a finding says, the reference's `Marketplace Validation *` strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FindingKind {
    /// The folder is fine (`Marketplace Validation Log`).
    Fine,
    /// A stock folder must be in a version folder; `fixed` when the
    /// validation nested it (`Marketplace Validation Warning Stock`).
    StockMisplaced {
        /// Whether the validation fixed it.
        fixed: bool,
    },
    /// The item or folder may not be sold (`Marketplace Validation Error`
    /// and the refusal).
    Refused(Refusal),
    /// An empty version folder (`Marketplace Validation Error Empty Version`).
    EmptyVersion,
    /// An empty stock folder (`Marketplace Validation Error Empty Stock`).
    EmptyStock,
    /// An empty folder (`Marketplace Validation Warning Empty`).
    EmptyFolder,
    /// A stock folder created (`Marketplace Validation Warning Create Stock`).
    CreatedStock,
    /// A version folder created
    /// (`Marketplace Validation Warning Create Version`).
    CreatedVersion,
    /// An item moved (`Marketplace Validation Warning Move`).
    Moved,
    /// An emptied folder removed (`Marketplace Validation Warning Delete`).
    Removed,
    /// A stock folder holding a mix
    /// (`Marketplace Validation Error Mixed Stock`).
    MixedStock,
    /// A stock folder holding folders
    /// (`Marketplace Validation Error Subfolder In Stock`).
    SubfolderInStock,
    /// A no-copy item outside a stock folder
    /// (`Marketplace Validation Error Stock Item`).
    StockItem,
    /// An item directly in a listing folder
    /// (`Marketplace Validation Warning Unwrapped Item`).
    UnwrappedItem,
}

impl FindingKind {
    /// The Fluent key of what the finding says after the name.
    pub(crate) const fn message_key(self) -> &'static str {
        match self {
            Self::Fine => "marketplace-validation-fine",
            Self::StockMisplaced { fixed: true } => "marketplace-validation-stock-misplaced-fixed",
            Self::StockMisplaced { fixed: false } => "marketplace-validation-stock-misplaced",
            Self::Refused(_) => "marketplace-validation-refused",
            Self::EmptyVersion => "marketplace-validation-empty-version",
            Self::EmptyStock => "marketplace-validation-empty-stock",
            Self::EmptyFolder => "marketplace-validation-empty-folder",
            Self::CreatedStock => "marketplace-validation-created-stock",
            Self::CreatedVersion => "marketplace-validation-created-version",
            Self::Moved => "marketplace-validation-moved",
            Self::Removed => "marketplace-validation-removed",
            Self::MixedStock => "marketplace-validation-mixed-stock",
            Self::SubfolderInStock => "marketplace-validation-subfolder-in-stock",
            Self::StockItem => "marketplace-validation-stock-item",
            Self::UnwrappedItem => "marketplace-validation-unwrapped-item",
        }
    }
}

/// One line of the validation report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    /// How far the line is indented, in steps of four spaces.
    pub(crate) indent: usize,
    /// How serious it is.
    pub(crate) level: Level,
    /// The folder or item it is about.
    pub(crate) name: String,
    /// What it says.
    pub(crate) kind: FindingKind,
}

/// One change to the inventory or the listings, in the order it is made.
/// Folder keys a [`PlanStep::CreateFolder`] introduced stand for the folder
/// the grid makes (see [`super::ops`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlanStep {
    /// Make a folder.
    CreateFolder {
        /// The key the folder is asked for under.
        folder: InventoryFolderKey,
        /// Where.
        parent: InventoryFolderKey,
        /// Its type: a plain folder or a stock folder.
        folder_type: FolderType,
        /// Its name.
        name: String,
    },
    /// Move an item.
    MoveItem {
        /// The item.
        item: InventoryKey,
        /// Where to.
        to: InventoryFolderKey,
    },
    /// Copy an item, keeping the original.
    CopyItem {
        /// The item.
        item: InventoryKey,
        /// Where to.
        to: InventoryFolderKey,
    },
    /// Move a folder.
    MoveFolder {
        /// The folder.
        folder: InventoryFolderKey,
        /// Where to.
        to: InventoryFolderKey,
    },
    /// Copy a folder and everything in it, keeping the original (the
    /// reference's `copy_inventory_category`).
    CopyFolder {
        /// The folder.
        folder: InventoryFolderKey,
        /// Where to.
        to: InventoryFolderKey,
        /// Move the no-copy items rather than leave them behind.
        move_no_copy: bool,
    },
    /// Put a folder the validation emptied in the Trash.
    TrashFolder(InventoryFolderKey),
    /// Create the listing of a listing folder.
    CreateListing {
        /// The listing folder.
        folder: InventoryFolderKey,
        /// The listing's name.
        name: String,
        /// Its version folder, if it has a single one.
        version: Option<InventoryFolderKey>,
        /// That version folder's stock.
        count: StockCount,
    },
    /// List or unlist a listing.
    ActivateListing {
        /// The listing folder.
        listing: InventoryFolderKey,
        /// List (`true`) or unlist.
        activate: bool,
        /// The listing's stock.
        count: StockCount,
    },
    /// Point a listing at another version folder.
    SetVersionFolder {
        /// The listing folder.
        listing: InventoryFolderKey,
        /// The new version folder, `None` for none.
        version: Option<InventoryFolderKey>,
        /// The new version folder's stock.
        count: StockCount,
    },
}

/// What a validation found and what it would change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Validation {
    /// Whether the folder validated: nothing that stops a listing was found
    /// (fixed problems count as found, as in the reference).
    pub(crate) ok: bool,
    /// The report, line by line.
    pub(crate) findings: Vec<Finding>,
    /// The changes that fix the listing, in order (empty without fixing).
    pub(crate) plan: Vec<PlanStep>,
    /// An existing stock folder had to be split
    /// (`AlertMerchantStockFolderSplit`).
    pub(crate) stock_split: bool,
}

impl Validation {
    /// Whether any line is a warning or an error, the reference's test for
    /// showing anything but `Marketplace Validation No Error`.
    pub(crate) fn has_problems(&self) -> bool {
        self.findings
            .iter()
            .any(|finding| finding.level > Level::Info)
    }
}

/// The key a group of a folder's items is sorted under: one for every
/// copyable item, one per inventory type and next-owner permissions for the
/// no-copy ones (the reference's composite `(type, permissions)` key, ordered
/// the same way, the copyable key after every type).
fn group_key(stock_key: Option<(i32, u32)>) -> u32 {
    stock_key.map_or(COPYABLE_GROUP, |(inv_type, next_owner)| {
        let inv_type = u32::try_from(inv_type).map_or(0xFF, |code| code & 0xFF);
        (inv_type << 24) | (next_owner & 0x00FF_FFFF)
    })
}

/// The key the copyable items are sorted under.
const COPYABLE_GROUP: u32 = 0xFF00_0000;

/// The validation's walk state.
struct Walk<'a> {
    /// The snapshot being validated and rearranged.
    tree: &'a mut MarketTree,
    /// Whether to fix what can be fixed.
    fix: bool,
    /// Mints the key of a new folder.
    new_key: &'a mut dyn FnMut() -> InventoryFolderKey,
    /// What has been found and planned.
    out: Validation,
    /// The folders this validation made, which its own walk does not visit
    /// again (the reference's walk does not see them: they are made
    /// asynchronously).
    created: HashSet<InventoryFolderKey>,
}

/// Validate `folder`, fixing what can be fixed when `fix` is set (the
/// reference's `validate_marketplacelistings`). A folder outside the
/// Marketplace Listings folder is checked as a would-be listing and never
/// fixed. `new_key` mints the key a new folder is asked for under.
pub(crate) fn validate(
    tree: &mut MarketTree,
    folder: InventoryFolderKey,
    fix: bool,
    new_key: &mut dyn FnMut() -> InventoryFolderKey,
) -> Validation {
    let depth = tree.depth(MarketNode::Folder(folder));
    let (depth, fix) = match depth {
        Some(depth) => (depth, fix),
        None => (1, false),
    };
    let mut walk = Walk {
        tree,
        fix,
        new_key,
        out: Validation {
            ok: true,
            ..Validation::default()
        },
        created: HashSet::new(),
    };
    walk.folder(folder, depth);
    walk.out
}

impl Walk<'_> {
    /// Record a line of the report.
    fn note(&mut self, depth: usize, level: Level, name: &str, kind: FindingKind) {
        self.out.findings.push(Finding {
            indent: depth.saturating_sub(1),
            level,
            name: name.to_owned(),
            kind,
        });
    }

    /// Plan a new folder, made at once in the snapshot.
    fn create(
        &mut self,
        parent: InventoryFolderKey,
        folder_type: FolderType,
        name: &str,
    ) -> InventoryFolderKey {
        let folder = (self.new_key)();
        self.tree.add_folder(folder, parent, folder_type, name);
        self.created.insert(folder);
        self.out.plan.push(PlanStep::CreateFolder {
            folder,
            parent,
            folder_type,
            name: name.to_owned(),
        });
        folder
    }

    /// Plan putting an emptied folder in the Trash.
    fn trash(&mut self, depth: usize, folder: InventoryFolderKey, name: &str) {
        self.note(depth, Level::Warning, name, FindingKind::Removed);
        self.tree.remove_folder(folder);
        self.out.plan.push(PlanStep::TrashFolder(folder));
    }

    /// Validate one folder at `depth`, then the folders in it.
    #[expect(
        clippy::too_many_lines,
        reason = "one walk step of the reference's validation, kept in its order"
    )]
    fn folder(&mut self, folder: InventoryFolderKey, depth: usize) {
        let Some(info) = self.tree.folder(folder).cloned() else {
            return;
        };
        let is_stock = info.folder_type == FolderType::MarketplaceStock;
        // A version folder must be marketplace ready.
        if depth == 2
            && let Err(refusal) =
                self.tree
                    .can_move_folder(Some(folder), folder, folder, 0, self.fix, false)
        {
            self.out.ok = false;
            self.note(
                depth,
                Level::Error,
                &info.name,
                FindingKind::Refused(refusal),
            );
        }
        // A stock folder must be inside a version folder.
        if is_stock && depth <= 2 {
            if self.fix {
                self.note(
                    depth,
                    Level::Warning,
                    &info.name,
                    FindingKind::StockMisplaced { fixed: true },
                );
                if let Some(parent) = info.parent {
                    let wrapper = self.create(parent, FolderType::None, &info.name);
                    self.tree.move_folder(folder, wrapper);
                    self.out.plan.push(PlanStep::MoveFolder {
                        folder,
                        to: wrapper,
                    });
                    self.folder(wrapper, depth.saturating_add(1));
                }
                self.out.ok = false;
                return;
            }
            self.out.ok = false;
            self.note(
                depth,
                Level::Error,
                &info.name,
                FindingKind::StockMisplaced { fixed: false },
            );
        }
        // Sort the items by kind, testing and skipping the unsellable ones.
        let mut groups: BTreeMap<u32, Vec<InventoryKey>> = BTreeMap::new();
        let mut has_bad_items = false;
        for &item in &info.items {
            let Some(facts) = self.tree.item(item).cloned() else {
                continue;
            };
            if let Err(refusal) = self.tree.can_sell(item) {
                has_bad_items = true;
                if self.fix {
                    self.note(
                        depth,
                        Level::Error,
                        &facts.name,
                        FindingKind::Refused(refusal),
                    );
                }
                continue;
            }
            groups
                .entry(group_key(facts.stock_key()))
                .or_default()
                .push(item);
        }
        let count = groups.len();
        let unique_key = match (count, groups.keys().next()) {
            (1, Some(&key)) => key,
            _other => COPYABLE_GROUP,
        };
        let has_subfolders = !info.children.is_empty();
        if count == 0 && !has_bad_items {
            if !has_subfolders {
                if depth == 2 {
                    // An empty version folder is only a warning: the listing
                    // is not delivered, but only the service unlists it.
                    self.note(depth, Level::Warning, &info.name, FindingKind::EmptyVersion);
                } else if is_stock && depth > 2 {
                    // An empty stock folder is only out of stock.
                    self.note(depth, Level::Warning, &info.name, FindingKind::EmptyStock);
                } else {
                    self.note(depth, Level::Warning, &info.name, FindingKind::EmptyFolder);
                }
            } else if self.out.ok && depth >= 1 {
                self.note(depth, Level::Info, &info.name, FindingKind::Fine);
            }
        } else if count == 1
            && !has_bad_items
            && ((unique_key == COPYABLE_GROUP && depth > 1)
                || (is_stock && depth > 2 && !has_subfolders))
        {
            if self.out.ok && depth >= 1 {
                self.note(depth, Level::Info, &info.name, FindingKind::Fine);
            }
        } else {
            if self.fix && !has_bad_items {
                if is_stock && (count >= 2 || has_subfolders) {
                    self.out.stock_split = true;
                }
                let wrap = count > 1
                    || depth == 1
                    || (is_stock && unique_key == COPYABLE_GROUP)
                    || (!is_stock && unique_key != COPYABLE_GROUP);
                if wrap {
                    let parent = if depth > 2 { info.parent } else { Some(folder) };
                    for (&key, items) in &groups {
                        let Some(parent) = parent else {
                            continue;
                        };
                        let name = if depth >= 1 {
                            info.name.clone()
                        } else {
                            items
                                .last()
                                .and_then(|&item| self.tree.item(item))
                                .map(|item| item.name.clone())
                                .unwrap_or_default()
                        };
                        let (folder_type, kind) = if key == COPYABLE_GROUP {
                            (FolderType::None, FindingKind::CreatedVersion)
                        } else {
                            (FolderType::MarketplaceStock, FindingKind::CreatedStock)
                        };
                        self.note(depth, Level::Warning, &name, kind);
                        let new_folder = self.create(parent, folder_type, &name);
                        for &item in items.iter().rev() {
                            let name = self
                                .tree
                                .item(item)
                                .map(|item| item.name.clone())
                                .unwrap_or_default();
                            self.note(depth, Level::Warning, &name, FindingKind::Moved);
                            self.tree.move_item(item, new_folder);
                            self.out.plan.push(PlanStep::MoveItem {
                                item,
                                to: new_folder,
                            });
                        }
                        if parent != folder && self.is_empty(folder) {
                            self.trash(depth, folder, &info.name);
                        }
                    }
                }
                // A stock folder holds no folders: those move up.
                if is_stock
                    && self.tree.folder(folder).is_some()
                    && let Some(parent) = info.parent
                {
                    let subfolders = self
                        .tree
                        .folder(folder)
                        .map(|info| info.children.clone())
                        .unwrap_or_default();
                    for subfolder in subfolders {
                        self.tree.move_folder(subfolder, parent);
                        self.out.plan.push(PlanStep::MoveFolder {
                            folder: subfolder,
                            to: parent,
                        });
                        self.folder(subfolder, depth);
                    }
                }
            } else {
                // Not fixing: report everything there is.
                if self.out.ok && depth >= 1 {
                    if is_stock && count >= 2 {
                        self.out.ok = false;
                        self.note(depth, Level::Error, &info.name, FindingKind::MixedStock);
                    } else if is_stock && has_subfolders {
                        self.out.ok = false;
                        self.note(
                            depth,
                            Level::Error,
                            &info.name,
                            FindingKind::SubfolderInStock,
                        );
                    } else {
                        self.note(depth, Level::Info, &info.name, FindingKind::Fine);
                    }
                }
                for &item in &info.items {
                    let Some(facts) = self.tree.item(item).cloned() else {
                        continue;
                    };
                    let kind = match self.tree.can_sell(item) {
                        Err(refusal) => Some(FindingKind::Refused(refusal)),
                        Ok(()) if !facts.copy && !is_stock => Some(FindingKind::StockItem),
                        Ok(()) if depth == 1 => Some(FindingKind::UnwrappedItem),
                        Ok(()) => None,
                    };
                    if let Some(kind) = kind {
                        self.out.ok = false;
                        self.note(depth.saturating_add(1), Level::Error, &facts.name, kind);
                    }
                }
            }
            // A folder left empty goes.
            if self.tree.folder(folder).is_some() && self.is_empty(folder) {
                self.trash(depth, folder, &info.name);
                self.out.ok &= !has_bad_items;
                return;
            }
        }
        // The folders inside, alphabetically.
        let mut children: Vec<(String, InventoryFolderKey)> = self
            .tree
            .folder(folder)
            .map(|info| {
                info.children
                    .iter()
                    .filter(|child| !self.created.contains(child))
                    .filter_map(|&child| {
                        self.tree
                            .folder(child)
                            .map(|child_info| (child_info.name.clone(), child))
                    })
                    .collect()
            })
            .unwrap_or_default();
        children.sort();
        for (_name, child) in children {
            self.folder(child, depth.saturating_add(1));
        }
        self.out.ok &= !has_bad_items;
    }

    /// Whether a folder holds nothing at all.
    fn is_empty(&self, folder: InventoryFolderKey) -> bool {
        self.tree
            .folder(folder)
            .is_some_and(|info| info.items.is_empty() && info.children.is_empty())
    }
}
