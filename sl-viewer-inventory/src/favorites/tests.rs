//! The favorites' rows over the outfits' fixture inventory: which are listed,
//! in what order, what is marked worn, and what adding one sends.

use super::*;
use crate::outfits::tests::{
    BLUE_SHIRT, HAT, RED_SHIRT, ROOT, SHAPE, TALL_SHAPE, WAVE, folder, folder_key, inventory,
    item_key, link, original,
};
use pretty_assertions::assert_eq;
use sl_client_bevy::{FolderType, InventoryItemOrFolderKey};

/// `#Firestorm`.
const FIRESTORM: u128 = 0x120;
/// `#Wearable Favorites`.
pub(crate) const FAVORITES: u128 = 0x121;
/// Its subfolder *Work*.
pub(crate) const WORK: u128 = 0x122;
/// Its subfolder *beach*.
pub(crate) const BEACH: u128 = 0x123;

/// The link to the hat among the favorites themselves.
pub(crate) const HAT_LINK: u128 = 0x60;
/// The link to the tall shape there.
pub(crate) const SHAPE_LINK: u128 = 0x61;
/// The link to the hat in *Work*.
pub(crate) const WORK_HAT_LINK: u128 = 0x62;
/// The link to the red shirt in *Work*.
pub(crate) const SHIRT_LINK: u128 = 0x63;

/// `link` made at `at`.
fn made_at(link: ItemInfo, at: i32) -> ItemInfo {
    ItemInfo {
        creation_date: at,
        ..link
    }
}

/// The outfits' inventory, *Summer* worn (the shape, both shirts and the hat),
/// with favorites: the hat and the tall shape, and in *Work* the hat again and
/// the red shirt.
pub(crate) fn with_favorites() -> InventoryModel {
    let mut model = inventory();
    model.merge_folders(
        &[
            folder(FIRESTORM, Some(ROOT), "#Firestorm", FolderType::None),
            folder(
                FAVORITES,
                Some(FIRESTORM),
                FAVORITES_FOLDER,
                FolderType::None,
            ),
            folder(WORK, Some(FAVORITES), "Work", FolderType::None),
            folder(BEACH, Some(FAVORITES), "beach", FolderType::None),
        ],
        false,
    );
    model.set_items(
        folder_key(FAVORITES),
        &[
            made_at(link(HAT_LINK, FAVORITES, &original(HAT), ""), 10),
            made_at(link(SHAPE_LINK, FAVORITES, &original(TALL_SHAPE), ""), 30),
        ],
    );
    model.set_items(
        folder_key(WORK),
        &[
            made_at(link(WORK_HAT_LINK, WORK, &original(HAT), ""), 40),
            made_at(link(SHIRT_LINK, WORK, &original(RED_SHIRT), ""), 20),
        ],
    );
    model.set_favorites_folder(Some((folder_key(FAVORITES), true)));
    model
}

/// The rows of `model` for `shown`, `filter` and `order`, the hat worn.
fn rows(
    model: &InventoryModel,
    shown: Option<u128>,
    filter: &str,
    order: FavoritesOrder,
) -> Vec<FavoriteRow> {
    favorite_rows(
        model,
        &FavoritesView {
            top: folder_key(FAVORITES),
            shown: shown.map(folder_key),
            filter,
            order,
            worn_attachments: &HashSet::from([item_key(HAT)]),
            worn_mark: "(worn)",
        },
    )
}

/// The items `rows` stand for.
fn targets(rows: &[FavoriteRow]) -> Vec<Option<InventoryKey>> {
    rows.iter().map(|row| row.target).collect()
}

/// The item keys `ids`, as [`targets`] gives them.
fn keys(ids: &[u128]) -> Vec<Option<InventoryKey>> {
    ids.iter().map(|id| Some(item_key(*id))).collect()
}

/// All favorites are those of every folder, an item in two of them once; a
/// subfolder shows its own.
#[test]
fn all_favorites_lists_each_item_once() {
    let model = with_favorites();
    let all = rows(&model, None, "", FavoritesOrder::Name);
    assert_eq!(targets(&all), keys(&[HAT, RED_SHIRT, TALL_SHAPE]));
    let work = rows(&model, Some(WORK), "", FavoritesOrder::Name);
    assert_eq!(targets(&work), keys(&[HAT, RED_SHIRT]));
    assert_eq!(rows(&model, Some(BEACH), "", FavoritesOrder::Name), vec![]);
}

/// What is worn is marked, and what is not is not.
#[test]
fn the_worn_favorites_are_marked() {
    let model = with_favorites();
    let all = rows(&model, None, "", FavoritesOrder::Name);
    let worn: Vec<bool> = all.iter().map(|row| row.worn).collect();
    assert_eq!(worn, vec![true, true, false]);
    let marked: Vec<bool> = all.iter().map(|row| row.text.ends_with("(worn)")).collect();
    assert_eq!(marked, worn);
}

/// The orders: newest link first, an item in two folders by its newer link; by
/// type, which puts clothing before objects before body parts.
#[test]
fn the_orders_follow_the_reference() {
    let model = with_favorites();
    let newest = rows(&model, None, "", FavoritesOrder::Newest);
    assert_eq!(targets(&newest), keys(&[HAT, TALL_SHAPE, RED_SHIRT]));
    let by_type = rows(&model, None, "", FavoritesOrder::TypeName);
    assert_eq!(targets(&by_type), keys(&[RED_SHIRT, HAT, TALL_SHAPE]));
}

/// By layer, a slot's outermost clothing is first; by name it is not.
#[test]
fn the_layer_order_puts_the_outer_layer_first() {
    let mut model = with_favorites();
    model.set_items(
        folder_key(BEACH),
        &[
            link(0x70, BEACH, &original(BLUE_SHIRT), "@400"),
            link(0x71, BEACH, &original(RED_SHIRT), "@401"),
        ],
    );
    let layers = rows(&model, Some(BEACH), "", FavoritesOrder::TypeLayer);
    assert_eq!(targets(&layers), keys(&[RED_SHIRT, BLUE_SHIRT]));
    let names = rows(&model, Some(BEACH), "", FavoritesOrder::TypeName);
    assert_eq!(targets(&names), keys(&[BLUE_SHIRT, RED_SHIRT]));
}

/// The setting's values are the reference's, and an unknown one is the
/// default.
#[test]
fn the_order_setting_round_trips() {
    for value in 0..4 {
        assert_eq!(FavoritesOrder::from_setting(value).setting(), value);
    }
    assert_eq!(FavoritesOrder::from_setting(9), FavoritesOrder::default());
}

/// The filter matches any case, inside the name.
#[test]
fn the_filter_keeps_the_matching_names() {
    let model = with_favorites();
    let found = rows(&model, None, " SHIRT ", FavoritesOrder::Name);
    assert_eq!(targets(&found), keys(&[RED_SHIRT]));
}

/// A link to an item the inventory does not hold yet is listed by its own
/// name; one to something not worn, such as a gesture, is not listed.
#[test]
fn an_unknown_item_is_listed_by_its_link() {
    let mut model = with_favorites();
    let mut far = original(HAT);
    far.item_id = item_key(0x999);
    far.name = "Far hat".to_owned();
    model.set_items(
        folder_key(BEACH),
        &[
            link(0x70, BEACH, &far, ""),
            link(0x71, BEACH, &original(WAVE), ""),
        ],
    );
    let found = rows(&model, Some(BEACH), "", FavoritesOrder::Name);
    assert_eq!(targets(&found), vec![None]);
    assert!(
        found.iter().all(|row| row.text.contains("Far hat")),
        "{found:?}"
    );
}

/// The subfolders are offered by name, whatever its case.
#[test]
fn the_folders_are_sorted_by_name() {
    let model = with_favorites();
    let names: Vec<&str> = favorite_folders(&model, folder_key(FAVORITES))
        .into_iter()
        .map(|info| info.name.as_str())
        .collect();
    assert_eq!(names, vec!["beach", "Work"]);
}

/// Adding links each item once, to the item a link names, and leaves out what
/// the folder holds and what cannot be worn.
#[test]
fn adding_links_what_is_not_there_yet() {
    let model = with_favorites();
    let items = [
        original(HAT),
        original(RED_SHIRT),
        link(0x80, WORK, &original(RED_SHIRT), ""),
        original(SHAPE),
        original(WAVE),
    ];
    let commands = favorite_commands(&model, folder_key(FAVORITES), &items);
    let linked: Vec<InventoryItemOrFolderKey> = commands
        .iter()
        .filter_map(|command| match command {
            Command::LinkInventoryItem(link) if link.folder_id == folder_key(FAVORITES) => {
                Some(link.linked_id)
            }
            _other => None,
        })
        .collect();
    assert_eq!(
        linked,
        vec![
            InventoryItemOrFolderKey::Item(item_key(RED_SHIRT)),
            InventoryItemOrFolderKey::Item(item_key(SHAPE)),
        ]
    );
    assert_eq!(commands.len(), 2);
}
