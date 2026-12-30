//! The rows of the Places window's landmark lists, as pure functions of the
//! inventory: a folder's subfolders and landmarks as a tree, and the folders
//! landmarks can be filed in.

use std::cmp::Reverse;
use std::collections::HashSet;

use sl_client_bevy::{AssetType, FolderType, InventoryFolderKey, InventoryKey, ItemInfo};

use crate::inventory::InventoryModel;
use sl_viewer_inventory::outfits::is_item_link;

/// The indent of one level: two em spaces.
const INDENT: &str = "\u{2003}\u{2003}";

/// How deep the tree is followed, which no inventory reaches but one with a
/// folder inside itself.
const MAX_DEPTH: usize = 32;

/// What a row stands for; it keeps the selection across a rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LandmarkRowKey {
    /// A folder.
    Folder(InventoryFolderKey),
    /// A landmark, or a link to one, by its own id.
    Item(InventoryKey),
}

/// One row of a landmark list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LandmarkRow {
    /// What it stands for.
    pub(crate) key: LandmarkRowKey,
    /// What it reads.
    pub(crate) text: String,
}

/// How a list is shown.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LandmarkView<'a> {
    /// The folder whose contents it lists.
    pub(crate) root: InventoryFolderKey,
    /// The filter, matched against the names in any case.
    pub(crate) filter: &'a str,
    /// The folders opened.
    pub(crate) open: &'a HashSet<InventoryFolderKey>,
    /// Landmarks newest first, rather than by name.
    pub(crate) by_date: bool,
}

/// The landmark the entry `entry` is or links to.
pub(crate) fn landmark_of<'model>(
    model: &'model InventoryModel,
    entry: &'model ItemInfo,
) -> Option<&'model ItemInfo> {
    let target = if is_item_link(entry) {
        model.find_item(InventoryKey::from(entry.asset_id))?
    } else {
        entry
    };
    (target.asset_type == AssetType::Landmark).then_some(target)
}

/// The list's rows: each folder's subfolders and then its landmarks, a folder's
/// contents only where it is open. A filter opens every folder that has a
/// match in it and leaves the others out, but for one whose own name matches.
pub(crate) fn landmark_rows(model: &InventoryModel, view: &LandmarkView<'_>) -> Vec<LandmarkRow> {
    let filter = view.filter.trim().to_lowercase();
    let mut rows = Vec::new();
    push_contents(model, view, &filter, view.root, 0, &mut rows);
    rows
}

/// [`landmark_rows`] of one folder's contents.
fn push_contents(
    model: &InventoryModel,
    view: &LandmarkView<'_>,
    filter: &str,
    folder: InventoryFolderKey,
    depth: usize,
    rows: &mut Vec<LandmarkRow>,
) {
    if depth >= MAX_DEPTH {
        return;
    }
    let indent = INDENT.repeat(depth);
    let inner = depth.saturating_add(1);
    for child in named_children(model, folder) {
        let (id, name) = child;
        let mut contents = Vec::new();
        let open = !filter.is_empty() || view.open.contains(&id);
        if open {
            push_contents(model, view, filter, id, inner, &mut contents);
        }
        if contents.is_empty() && !name.to_lowercase().contains(filter) {
            continue;
        }
        let mark = if open { '\u{25be}' } else { '\u{25b8}' };
        rows.push(LandmarkRow {
            key: LandmarkRowKey::Folder(id),
            text: format!("{indent}{mark} {name}"),
        });
        rows.append(&mut contents);
    }
    let mut landmarks: Vec<(&ItemInfo, &ItemInfo)> = model
        .loaded_items_of(folder)
        .iter()
        .filter_map(|entry| Some((entry, landmark_of(model, entry)?)))
        .filter(|(entry, _landmark)| entry.name.to_lowercase().contains(filter))
        .collect();
    landmarks.sort_by_cached_key(|(entry, landmark)| {
        (
            view.by_date.then_some(Reverse(landmark.creation_date)),
            entry.name.to_lowercase(),
            entry.item_id,
        )
    });
    rows.extend(landmarks.into_iter().map(|(entry, _landmark)| LandmarkRow {
        key: LandmarkRowKey::Item(entry.item_id),
        text: format!("{indent}{}", entry.name),
    }));
}

/// The subfolders of `folder` with their names, by name.
fn named_children(
    model: &InventoryModel,
    folder: InventoryFolderKey,
) -> Vec<(InventoryFolderKey, &str)> {
    let mut children: Vec<(InventoryFolderKey, &str)> = model
        .child_folders_of(folder)
        .iter()
        .filter_map(|child| model.folder_info(*child))
        .map(|info| (info.folder_id, info.name.as_str()))
        .collect();
    children.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
    children
}

/// The folders a landmark can be filed in, with what they are called: the
/// Landmarks folder, the Favorites bar's, and the subfolders of the Landmarks
/// folder by their paths in it.
pub(crate) fn filing_folders(
    model: &InventoryModel,
    landmarks: &str,
    favorites: &str,
) -> Vec<(InventoryFolderKey, String)> {
    let root = model.folder_by_type(FolderType::Landmark);
    let bar = model.folder_by_type(FolderType::Favorite);
    let mut folders: Vec<(InventoryFolderKey, String)> = root
        .map(|root| (root, landmarks.to_owned()))
        .into_iter()
        .chain(bar.map(|bar| (bar, favorites.to_owned())))
        .collect();
    if let Some(root) = root {
        push_paths(model, root, "", 0, &mut folders);
    }
    folders
}

/// [`filing_folders`] of the subfolders of `folder`, whose own path is
/// `prefix`.
fn push_paths(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    prefix: &str,
    depth: usize,
    folders: &mut Vec<(InventoryFolderKey, String)>,
) {
    if depth >= MAX_DEPTH {
        return;
    }
    for (id, name) in named_children(model, folder) {
        // The bar's folder can be a subfolder of Landmarks and is listed.
        if folders.iter().any(|(known, _name)| *known == id) {
            continue;
        }
        let path = format!("{prefix}{name}");
        let below = format!("{path}/");
        folders.push((id, path));
        push_paths(model, id, &below, depth.saturating_add(1), folders);
    }
}

#[cfg(test)]
pub(crate) mod tests;
