//! What the viewer does to `#RLV` on its own: filing a folder an object gives
//! into it ("give to `#RLV`"), and renaming what is worn from it so its name
//! says where it goes (`RLVaSharedInvAutoRename`).
//!
//! Both are decisions over the shared inventory, made here; carrying them out
//! — the folder creates, moves and renames, and waiting for each to land — is
//! the consumer's, as it is for an outfit change.
//!
//! **Give to `#RLV`** (`RlvGiveToRLVOffer`, `rlvinventory.cpp:505`). An object
//! that hands over a folder named `#RLV/~cuffs/left` asks for it to be filed
//! as `#RLV/~cuffs/left`: the folders along the way are found or made, and the
//! given folder is moved to the last of them and renamed to the last name. The
//! viewer accepts such an offer into `#RLV` rather than its usual folder, and
//! never accepts it silently ([`is_give_to_rlv_offer`]).
//!
//! **Rename on wear** (`RlvRenameOnWearObserver`, `rlvinventory.cpp:403`). An
//! object worn from under `#RLV` whose name and folder name no attachment
//! point is renamed `Name (skull)`, so the next `@attach` of its folder puts it
//! back where it was. An item the agent may not modify cannot be renamed; its
//! folder is named `.(skull)` instead, or, where that folder holds more than
//! it, a new `.(skull)` folder is made for it.

use uuid::Uuid;

use crate::inventory::{
    PUT_INV_MAX_DEPTH, PUT_INV_PREFIX, PUT_INV_SEPARATOR, RlvInventorySource, RlvItemKind,
    RlvSharedInventory, attach_point_of_item,
};
use crate::query::{RlvAttachmentPoint, SHARED_ROOT_FOLDER};

/// The longest name an inventory item or folder may have, in bytes
/// (`DB_INV_ITEM_NAME_STR_LEN`).
pub const INVENTORY_NAME_MAX_BYTES: usize = 63;

/// The name a folder is made with when nobody names it
/// (`LLViewerFolderType::lookupNewCategoryName(FT_NONE)`), which rename on wear
/// treats as a name nobody chose.
pub const NEW_FOLDER_NAME: &str = "New Folder";

/// What an object's offer text holds after the quoted name on Second Life:
/// where the object stands.
const OFFER_LOCATION_TOKEN: &str = "'  ( http://";

/// Whether an inventory offer is one the reference files into `#RLV`
/// (`RlvInventory::isGiveToRLVOffer`, `rlvinventory.cpp:369`): a folder whose
/// name starts with [`PUT_INV_PREFIX`]. An object's offer quotes the name,
/// so there the prefix starts at the second character; an agent's offer does
/// not.
///
/// The settings (`RestrainedLoveForbidGiveToRLV`) and whether there is an
/// `#RLV` folder are the caller's to add.
#[must_use]
pub fn is_give_to_rlv_offer(text: &str, is_folder: bool, from_object: bool) -> bool {
    let skip = usize::from(from_object);
    is_folder
        && text
            .get(skip..)
            .is_some_and(|rest| rest.starts_with(PUT_INV_PREFIX))
}

/// The name an object's offer gives, cut as the reference cuts it for the
/// `accepted_in_inv` and `declined` notices: what stands between the opening
/// quote and the `'  ( http://` the object's location starts with.
///
/// `None` where the text names no location — an OpenSim region writes none —
/// and the reference then sends no notice.
#[must_use]
pub fn offered_name_for_notice(text: &str) -> Option<&str> {
    let end = text.find(OFFER_LOCATION_TOKEN)?;
    text.get(1..end)
}

/// `name` as the inventory will take it (`LLInventoryObject::correctInventoryName`):
/// every byte outside ASCII a space, `|` a space, trimmed, and cut to
/// [`INVENTORY_NAME_MAX_BYTES`].
#[must_use]
pub fn correct_inventory_name(name: &str) -> String {
    let mut corrected = String::with_capacity(name.len());
    for character in name.chars() {
        if character == '|' {
            corrected.push(' ');
        } else if character.is_ascii() {
            corrected.push(character);
        } else {
            corrected.extend(core::iter::repeat_n(' ', character.len_utf8()));
        }
    }
    let trimmed = corrected.trim();
    // Everything left is ASCII, so any byte offset is a boundary.
    trimmed
        .get(..INVENTORY_NAME_MAX_BYTES)
        .unwrap_or(trimmed)
        .to_owned()
}

/// Where a given folder goes: what to make, and under what it ends up.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvGivePlan {
    /// The deepest folder of the path that exists already: `#RLV` or a folder
    /// below it, or the inventory root when there is no `#RLV` yet.
    pub found: Uuid,
    /// The folders to make below [`found`](Self::found), each inside the one
    /// before, in order — `#RLV` itself first when it is missing.
    pub create: Vec<String>,
    /// The name the given folder takes.
    pub name: String,
    /// The given folder's `#RLV`-relative path once it is there, which the
    /// `accepted_in_rlv` notice names.
    pub path: String,
}

/// Where the folder named `folder_name` is to be filed
/// (`RlvGiveToRLVOffer::createDestinationFolder` and `onCategoryCreateCallback`,
/// `rlvinventory.cpp:505`).
///
/// `None` for a name the reference does not file: no [`PUT_INV_PREFIX`],
/// fewer than two or more than [`PUT_INV_MAX_DEPTH`] names, or no inventory
/// root to make `#RLV` in.
#[must_use]
pub fn plan_give_to_rlv<S: RlvInventorySource + ?Sized>(
    folder_name: &str,
    shared: &RlvSharedInventory<'_, S>,
) -> Option<RlvGivePlan> {
    if !folder_name.starts_with(PUT_INV_PREFIX) {
        return None;
    }
    let names: Vec<&str> = folder_name.split(PUT_INV_SEPARATOR).collect();
    if names.len() < 2 || names.len() > PUT_INV_MAX_DEPTH {
        return None;
    }
    let (&first, rest) = names.split_first()?;
    if first != SHARED_ROOT_FOLDER {
        return None;
    }
    let (&last, along) = rest.split_last()?;
    let mut create = Vec::new();
    let mut found = match shared.shared_root() {
        Some(root) => root,
        None => {
            create.push(SHARED_ROOT_FOLDER.to_owned());
            shared.source().inventory_root()?
        }
    };
    let mut path = Vec::new();
    for &name in along {
        let existing = create
            .is_empty()
            .then(|| shared.child_named(found, name, false))
            .flatten();
        if let Some(folder) = existing {
            found = folder;
            path.push(
                shared
                    .source()
                    .folder_name(folder)
                    .unwrap_or_else(|| name.to_owned()),
            );
        } else {
            let corrected = correct_inventory_name(name);
            path.push(corrected.clone());
            create.push(corrected);
        }
    }
    path.push(last.to_owned());
    Some(RlvGivePlan {
        found,
        create,
        name: last.to_owned(),
        path: path.join("/"),
    })
}

/// What renaming a worn object takes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RlvRenameOnWear {
    /// Rename the item.
    Item {
        /// The item.
        item: Uuid,
        /// Its new name.
        name: String,
    },
    /// Rename the folder the item is in, which holds nothing else worn.
    Folder {
        /// The folder.
        folder: Uuid,
        /// Its new name.
        name: String,
    },
    /// Make a folder in the item's folder and move the item into it.
    NewFolder {
        /// The folder to make it in.
        parent: Uuid,
        /// The new folder's name.
        name: String,
        /// The item to move into it.
        item: Uuid,
    },
}

/// What renaming `item`, just worn on `point`, takes so its name or folder
/// says the point (`RlvRenameOnWearObserver::doneIdle`, `rlvinventory.cpp:403`),
/// or `None` where nothing is to be renamed: the item is a link, or not under
/// `#RLV`, or already says a point, or (for one the agent may not modify) sits
/// directly in `#RLV` or in a folded folder.
///
/// Whether the setting is on, and shared wear off, is the caller's to ask.
#[must_use]
pub fn plan_rename_on_wear<S: RlvInventorySource + ?Sized>(
    item: Uuid,
    point: RlvAttachmentPoint,
    shared: &RlvSharedInventory<'_, S>,
) -> Option<RlvRenameOnWear> {
    let root = shared.shared_root()?;
    let source = shared.source();
    let record = source.item(item)?;
    if record.is_link() || !shared.is_within(record.parent, root) {
        return None;
    }
    let legacy = shared.settings().legacy_naming;
    if attach_point_of_item(&record, source, legacy).is_some() {
        return None;
    }
    let point_name = point.name().to_lowercase();
    if point_name.is_empty() {
        return None;
    }
    if record.modifiable {
        let room = INVENTORY_NAME_MAX_BYTES.saturating_sub(point_name.len().saturating_add(3));
        let mut cut = record.name.len().min(room);
        while !record.name.is_char_boundary(cut) {
            cut = cut.saturating_sub(1);
        }
        let kept = record.name.get(..cut).unwrap_or_default();
        return Some(RlvRenameOnWear::Item {
            item,
            name: format!("{kept} ({point_name})"),
        });
    }
    let folder = record.parent;
    let folder_name = source.folder_name(folder)?;
    if folder == root || shared.is_folded(&folder_name) {
        return None;
    }
    let name = format!(".({point_name})");
    let lone_object = source
        .folder_items(folder)
        .iter()
        .filter(|entry| entry.kind == RlvItemKind::Object)
        .count()
        == 1;
    if folder_name == NEW_FOLDER_NAME && source.folder_parent(folder) != Some(root) && lone_object {
        Some(RlvRenameOnWear::Folder { folder, name })
    } else {
        Some(RlvRenameOnWear::NewFolder {
            parent: folder,
            name,
            item,
        })
    }
}

#[cfg(test)]
mod tests;
