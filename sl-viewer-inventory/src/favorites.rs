//! The **wearable favorites** as pure functions of the inventory: the folder
//! they are kept in, the rows of their list and the links that add to it
//! (`FSFloaterWearableFavorites`). The window is
//! [`crate::favorites_floater`].
//!
//! A favorite is a link in `#Firestorm/#Wearable Favorites` or in one of its
//! subfolders, so Firestorm shows the same ones.

use std::cmp::Reverse;
use std::collections::HashSet;

use sl_client_bevy::{
    Command, FolderInfo, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, Uuid,
};

use crate::inventory::{InventoryModel, item_glyph};
use crate::inventory_actions::{is_outfit_item, wearable_type_of};
use crate::outfit_rows::is_item_worn;
use crate::outfits::{is_item_link, item_link, link_targets};

/// The folder in `#Firestorm` that holds the favorites
/// (`FS_WEARABLE_FAVORITES_FOLDER`).
pub(crate) const FAVORITES_FOLDER: &str = "#Wearable Favorites";

/// How the list is sorted (`LLWearableItemsList::ESortOrder`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FavoritesOrder {
    /// By name (`E_SORT_BY_NAME`).
    Name,
    /// The link made last first (`E_SORT_BY_MOST_RECENT`).
    Newest,
    /// By type, and a slot's clothing from the outermost layer
    /// (`E_SORT_BY_TYPE_LAYER`).
    TypeLayer,
    /// By type, then name (`E_SORT_BY_TYPE_NAME`).
    #[default]
    TypeName,
}

impl FavoritesOrder {
    /// The order `FSWearableFavoritesSortOrder` names; the default for a value
    /// it does not know.
    pub(crate) const fn from_setting(value: u32) -> Self {
        match value {
            0 => Self::Name,
            1 => Self::Newest,
            2 => Self::TypeLayer,
            _other => Self::TypeName,
        }
    }

    /// The order's `FSWearableFavoritesSortOrder` value.
    pub(crate) const fn setting(self) -> u32 {
        match self {
            Self::Name => 0,
            Self::Newest => 1,
            Self::TypeLayer => 2,
            Self::TypeName => 3,
        }
    }
}

/// One favorite as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FavoriteRow {
    /// The link, or the item itself where one was put into the folder.
    pub(crate) entry: InventoryKey,
    /// The cell's text.
    pub(crate) text: String,
    /// The item it stands for, once the inventory holds it.
    pub(crate) target: Option<InventoryKey>,
    /// Whether that is worn.
    pub(crate) worn: bool,
}

/// What the list is built from beside the inventory.
pub(crate) struct FavoritesView<'a> {
    /// The favorites' folder.
    pub(crate) top: InventoryFolderKey,
    /// The subfolder shown, or `None` for all favorites.
    pub(crate) shown: Option<InventoryFolderKey>,
    /// The filter; any case, blank for none.
    pub(crate) filter: &'a str,
    /// The order.
    pub(crate) order: FavoritesOrder,
    /// The attachments worn now.
    pub(crate) worn_attachments: &'a HashSet<InventoryKey>,
    /// The mark after the name of what is worn.
    pub(crate) worn_mark: &'a str,
}

/// The favorites' subfolders, by name.
pub(crate) fn favorite_folders(
    model: &InventoryModel,
    top: InventoryFolderKey,
) -> Vec<&FolderInfo> {
    let mut folders: Vec<&FolderInfo> = model
        .child_folders_of(top)
        .iter()
        .filter_map(|folder| model.folder_info(*folder))
        .collect();
    folders.sort_by_cached_key(|info| info.name.to_lowercase());
    folders
}

/// The item an entry of a favorites folder stands for, by its id.
fn linked_id(entry: &ItemInfo) -> Uuid {
    if is_item_link(entry) {
        entry.asset_id
    } else {
        entry.item_id.uuid()
    }
}

/// The list's rows: the shown subfolder's favorites, or those of the whole
/// tree with each item once. A link whose item the inventory does not hold yet
/// is shown by its own name.
pub(crate) fn favorite_rows(model: &InventoryModel, view: &FavoritesView<'_>) -> Vec<FavoriteRow> {
    let entries: Vec<&ItemInfo> = view.shown.map_or_else(
        || {
            let mut seen = HashSet::new();
            let mut all = model.subtree_items(view.top);
            // Of an item's links the newest stands for it, whatever the order
            // of the folders.
            all.sort_by_key(|entry| (Reverse(entry.creation_date), entry.item_id.uuid()));
            all.into_iter()
                .filter(|entry| seen.insert(linked_id(entry)))
                .collect()
        },
        |folder| model.loaded_items_of(folder).iter().collect(),
    );
    let targets = link_targets(model, entries.iter().copied());
    let filter = view.filter.trim().to_lowercase();
    let mut shown: Vec<(&ItemInfo, Option<&ItemInfo>)> = entries
        .into_iter()
        .map(|entry| {
            let target = if is_item_link(entry) {
                targets.get(&entry.asset_id).copied()
            } else {
                Some(entry)
            };
            (entry, target)
        })
        .filter(|(entry, target)| is_outfit_item(target.unwrap_or(entry)))
        .filter(|(entry, target)| {
            filter.is_empty()
                || target
                    .unwrap_or(entry)
                    .name
                    .to_lowercase()
                    .contains(&filter)
        })
        .collect();
    sort_favorites(&mut shown, view.order);
    shown
        .into_iter()
        .map(|(entry, target)| {
            let item = target.unwrap_or(entry);
            let worn = is_item_worn(model, entry, target, view.worn_attachments);
            let glyph = item_glyph(item.inv_type, item.flags);
            let mark = if worn {
                format!(" {}", view.worn_mark)
            } else {
                String::new()
            };
            FavoriteRow {
                entry: entry.item_id,
                text: format!("{glyph} {}{mark}", item.name),
                target: target.map(|target| target.item_id),
                worn,
            }
        })
        .collect()
}

/// Sort `entries`, each with the item it names, by `order`
/// (`LLWearableItemNameComparator` and its siblings).
fn sort_favorites(entries: &mut [(&ItemInfo, Option<&ItemInfo>)], order: FavoritesOrder) {
    let name =
        |entry: &ItemInfo, target: Option<&ItemInfo>| target.unwrap_or(entry).name.to_uppercase();
    match order {
        FavoritesOrder::Name => {
            entries.sort_by_cached_key(|(entry, target)| name(entry, *target));
        }
        FavoritesOrder::Newest => entries.sort_by_cached_key(|(entry, target)| {
            (Reverse(entry.creation_date), name(entry, *target))
        }),
        FavoritesOrder::TypeLayer | FavoritesOrder::TypeName => {
            entries.sort_by_cached_key(|(entry, target)| {
                let (rank, slot) = type_rank(target.unwrap_or(entry));
                let layer = (order == FavoritesOrder::TypeLayer && rank == CLOTHING_RANK)
                    .then(|| Reverse(entry.description.clone()));
                (rank, slot, layer, name(entry, *target))
            });
        }
    }
}

/// Clothing's place among the types.
const CLOTHING_RANK: u8 = 1;

/// Where a type order puts `item`: clothing, objects, then body parts, and the
/// wearables by their slot.
fn type_rank(item: &ItemInfo) -> (u8, u8) {
    if item.inv_type != InventoryType::Wearable {
        return (2, 0);
    }
    let slot = wearable_type_of(item);
    let rank = if slot.is_body_part() {
        3
    } else {
        CLOTHING_RANK
    };
    (rank, slot.to_code())
}

/// The commands that add those of `items` to the favorites folder `folder`
/// that it does not hold yet: a link to each, or to what a link among them
/// names.
pub(crate) fn favorite_commands<'items>(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    items: impl IntoIterator<Item = &'items ItemInfo>,
) -> Vec<Command> {
    let mut held: HashSet<Uuid> = model
        .loaded_items_of(folder)
        .iter()
        .map(linked_id)
        .collect();
    items
        .into_iter()
        .filter(|item| is_outfit_item(item))
        .filter(|item| held.insert(linked_id(item)))
        .map(|item| {
            item_link(
                folder,
                InventoryKey::from(linked_id(item)),
                item.inv_type,
                &item.name,
                item.description.clone(),
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
