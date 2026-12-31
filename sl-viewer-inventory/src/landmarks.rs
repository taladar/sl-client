//! The agent's landmarks, as far as the inventory knows them.
//!
//! Read by the Places window, which lists them, and by the world map, which
//! tracks one picked from its list.

use sl_client_bevy::{AssetType, FolderType, InventoryFolderKey, ItemInfo};

use crate::inventory::InventoryModel;

/// The agent's own landmarks outside the Trash, as far as they are at hand.
#[must_use]
pub fn own_landmarks(model: &InventoryModel) -> Vec<&ItemInfo> {
    let trash = model.folder_by_type(FolderType::Trash);
    model
        .all_loaded_items()
        .filter(|item| item.asset_type == AssetType::Landmark && !item.asset_id.is_nil())
        .filter(|item| !model.is_library(item.folder_id))
        .filter(|item| !trash.is_some_and(|trash| model.is_within(item.folder_id, trash)))
        .collect()
}

/// The folders landmarks are kept in: the Landmarks folder and the Favorites
/// bar's, and everything below them.
#[must_use]
pub fn landmark_home_folders(model: &InventoryModel) -> Vec<InventoryFolderKey> {
    [FolderType::Landmark, FolderType::Favorite]
        .into_iter()
        .filter_map(|folder_type| model.folder_by_type(folder_type))
        .flat_map(|folder| model.subtree_folders(folder))
        .collect()
}
