//! The landmark lists' rows, and the inventory the crate's landmark tests
//! share.

use super::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, FolderInfo, FolderState, InventoryType, OwnerKey, Permissions5, SaleInfo, Uuid,
};

/// A folder's id.
pub(crate) fn folder_key(id: u128) -> InventoryFolderKey {
    InventoryFolderKey::from(Uuid::from_u128(id))
}

/// The agent's root folder.
pub(crate) const ROOT: u128 = 0x1;
/// The Landmarks folder.
pub(crate) const LANDMARKS: u128 = 0x2;
/// The Favorites bar's folder.
pub(crate) const FAVORITES: u128 = 0x3;
/// The Trash.
pub(crate) const TRASH: u128 = 0x4;
/// A folder of the Landmarks folder.
pub(crate) const SHOPS: u128 = 0x5;
/// A folder of that one.
pub(crate) const HATS: u128 = 0x6;

/// One folder.
fn folder(id: u128, parent: Option<u128>, name: &str, folder_type: FolderType) -> FolderInfo {
    FolderInfo {
        folder_id: folder_key(id),
        parent_id: parent.map(folder_key),
        name: name.to_owned(),
        folder_type,
        version: 1,
        state: FolderState::Loaded { version: 1 },
    }
}

/// The landmark item `id`, whose asset is `0x1000` further on, made at the
/// time `id`.
pub(crate) fn landmark(id: u128, folder: u128, name: &str) -> ItemInfo {
    ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(id)),
        folder_id: folder_key(folder),
        name: name.to_owned(),
        description: String::new(),
        asset_id: Uuid::from_u128(id.wrapping_add(0x1000)),
        asset_type: AssetType::Landmark,
        inv_type: InventoryType::Landmark,
        flags: 0,
        creation_date: i32::try_from(id).unwrap_or(0),
        owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xA9))),
        last_owner_id: Uuid::nil(),
        creator_id: AgentKey::from(Uuid::nil()),
        group: None,
        permissions: Permissions5::default(),
        sale: SaleInfo::default(),
    }
}

/// An inventory with the folders above and `items`, everything fetched.
pub(crate) fn inventory(items: &[ItemInfo]) -> InventoryModel {
    let mut model = InventoryModel::default();
    let folders = [
        folder(ROOT, None, "My Inventory", FolderType::RootInventory),
        folder(LANDMARKS, Some(ROOT), "Landmarks", FolderType::Landmark),
        folder(FAVORITES, Some(ROOT), "Favorites", FolderType::Favorite),
        folder(TRASH, Some(ROOT), "Trash", FolderType::Trash),
        folder(SHOPS, Some(LANDMARKS), "Shops", FolderType::None),
        folder(HATS, Some(SHOPS), "Hats", FolderType::None),
    ];
    model.merge_folders(&folders, false);
    for info in folders {
        let held: Vec<ItemInfo> = items
            .iter()
            .filter(|item| item.folder_id == info.folder_id)
            .cloned()
            .collect();
        model.set_items(info.folder_id, &held);
    }
    model
}

/// The texts of the Landmarks folder's rows.
fn texts(model: &InventoryModel, filter: &str, open: &[u128], by_date: bool) -> Vec<String> {
    let open = open.iter().copied().map(folder_key).collect();
    landmark_rows(
        model,
        &LandmarkView {
            root: folder_key(LANDMARKS),
            filter,
            open: &open,
            by_date,
        },
    )
    .into_iter()
    .map(|row| row.text)
    .collect()
}

/// Folders come first, each with its contents while it is open, and landmarks
/// after them by name or newest first. What is no landmark is not listed.
#[test]
fn a_folder_is_listed_as_a_tree() {
    let mut notecard = landmark(0x13, LANDMARKS, "Notes");
    notecard.asset_type = AssetType::Notecard;
    let model = inventory(&[
        landmark(0x10, LANDMARKS, "beach"),
        landmark(0x11, LANDMARKS, "Airport"),
        landmark(0x12, SHOPS, "Shoes"),
        notecard,
    ]);
    assert_eq!(
        texts(&model, "", &[], false),
        vec!["\u{25b8} Shops", "Airport", "beach"]
    );
    assert_eq!(
        texts(&model, "", &[SHOPS], true),
        vec![
            "\u{25be} Shops",
            "\u{2003}\u{2003}\u{25b8} Hats",
            "\u{2003}\u{2003}Shoes",
            "Airport",
            "beach",
        ]
    );
    // The later made is the higher id.
    let model = inventory(&[
        landmark(0x10, LANDMARKS, "Airport"),
        landmark(0x11, LANDMARKS, "Beach"),
    ]);
    assert_eq!(
        texts(&model, "", &[], true),
        vec!["\u{25b8} Shops", "Beach", "Airport"]
    );
}

/// A filter opens the folders that hold a match and drops the rest.
#[test]
fn a_filter_opens_what_it_finds() {
    let model = inventory(&[
        landmark(0x10, LANDMARKS, "Beach"),
        landmark(0x11, HATS, "Straw hat stall"),
    ]);
    assert_eq!(
        texts(&model, "STALL ", &[], false),
        vec![
            "\u{25be} Shops",
            "\u{2003}\u{2003}\u{25be} Hats",
            "\u{2003}\u{2003}\u{2003}\u{2003}Straw hat stall",
        ]
    );
    // A folder's own name is found too.
    assert_eq!(texts(&model, "shops", &[], false), vec!["\u{25be} Shops"]);
    assert_eq!(texts(&model, "moon", &[], false), Vec::<String>::new());
}

/// A link to a landmark is listed and stands for what it links.
#[test]
fn a_link_stands_for_its_landmark() -> Result<(), &'static str> {
    let mut link = landmark(0x20, FAVORITES, "Beach");
    link.asset_type = AssetType::Other(24);
    link.asset_id = Uuid::from_u128(0x10);
    let model = inventory(&[landmark(0x10, LANDMARKS, "Beach"), link.clone()]);
    let rows = landmark_rows(
        &model,
        &LandmarkView {
            root: folder_key(FAVORITES),
            filter: "",
            open: &HashSet::new(),
            by_date: false,
        },
    );
    assert_eq!(
        rows.first().map(|row| row.key),
        Some(LandmarkRowKey::Item(link.item_id))
    );
    let target = landmark_of(&model, &link).ok_or("the link resolves")?;
    assert_eq!(target.item_id, InventoryKey::from(Uuid::from_u128(0x10)));
    Ok(())
}

/// The folders to file in: the two of their own first, then the subfolders by
/// their paths.
#[test]
fn the_filing_folders_are_named_by_path() {
    let model = inventory(&[]);
    assert_eq!(
        filing_folders(&model, "Landmarks", "Favorites bar"),
        vec![
            (folder_key(LANDMARKS), "Landmarks".to_owned()),
            (folder_key(FAVORITES), "Favorites bar".to_owned()),
            (folder_key(SHOPS), "Shops".to_owned()),
            (folder_key(HATS), "Shops/Hats".to_owned()),
        ]
    );
}
