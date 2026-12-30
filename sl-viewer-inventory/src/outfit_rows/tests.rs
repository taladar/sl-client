//! The Appearance window's lists over the outfit fixtures.

use super::*;
use crate::outfits::tests::{
    BLUE_SHIRT, CLOTHING, COF, HAT, MY_OUTFITS, OFFICE, RED_SHIRT, SUMMER, TRASH, folder,
    folder_key, inventory, item, item_key, link, original, wearable, worn_summer,
};
use pretty_assertions::assert_eq;

/// The names of the outfits and items among `rows`, an outfit's in brackets.
fn names(rows: &[AppearanceRow]) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match row.key {
            AppearanceRowKey::Outfit(_) => Some(format!("[{}]", row.name)),
            AppearanceRowKey::Item(_) => Some(row.name.clone()),
            AppearanceRowKey::Heading(_) | AppearanceRowKey::Empty(_) => None,
        })
        .collect()
}

/// Build with a context over `filter`; the closure sees it before the build.
fn with_context<Out>(
    filter: &str,
    expanded: &[u128],
    change: impl FnOnce(&mut RowContext<'_>),
    build: impl FnOnce(&RowContext<'_>) -> Out,
) -> Out {
    let expanded = expanded.iter().copied().map(folder_key).collect();
    let worn = HashSet::from([item_key(HAT)]);
    let text = |key: &str| key.to_owned();
    let mut cx = RowContext {
        filter,
        whole_outfit: true,
        newest_first: false,
        expanded: &expanded,
        worn_attachments: &worn,
        text: &text,
    };
    change(&mut cx);
    build(&cx)
}

/// The outfits by name, an expanded one with its contents, and the one worn
/// marked.
#[test]
fn outfits_list_by_name_and_expand() {
    let model = inventory();
    let rows = with_context("", &[SUMMER], |_cx| {}, |cx| outfit_rows(&model, cx));
    assert_eq!(
        names(&rows),
        [
            "[Office]",
            "[Summer]",
            "Blue shirt",
            "Hat",
            "My shape",
            "Red shirt"
        ]
    );
    let worn: Vec<&str> = rows
        .iter()
        .filter(|row| row.worn)
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(
        worn,
        ["Summer", "Blue shirt", "Hat", "My shape", "Red shirt"]
    );
}

/// Newest first goes by the newest item in each outfit.
#[test]
fn outfits_sort_newest_first() {
    let mut model = inventory();
    let mut newer = link(0x30, OFFICE, &original(RED_SHIRT), "@400");
    newer.creation_date = 50;
    model.set_items(folder_key(OFFICE), &[newer]);
    let rows = |model: &InventoryModel| {
        with_context(
            "",
            &[],
            |cx| cx.newest_first = true,
            |cx| names(&outfit_rows(model, cx)),
        )
    };
    assert_eq!(rows(&model), ["[Office]", "[Summer]"]);
    let mut newest = link(0x23, SUMMER, &original(HAT), "");
    newest.creation_date = 60;
    model.set_items(folder_key(SUMMER), &[newest]);
    assert_eq!(rows(&model), ["[Summer]", "[Office]"]);
}

/// An outfit in a plain folder under My Outfits is listed, one in the Trash is
/// not.
#[test]
fn nested_outfits_are_listed_and_trashed_ones_are_not() {
    let mut model = inventory();
    model.merge_folders(
        &[
            folder(0x120, Some(MY_OUTFITS), "Winter things", FolderType::None),
            folder(0x121, Some(0x120), "Snow", FolderType::Outfit),
            folder(0x122, Some(TRASH), "Old", FolderType::Outfit),
        ],
        false,
    );
    let rows = with_context("", &[], |_cx| {}, |cx| outfit_rows(&model, cx));
    assert_eq!(names(&rows), ["[Office]", "[Snow]", "[Summer]"]);
}

/// A filter shows the outfits it matches by name or contents, whole or only
/// the matching items.
#[test]
fn the_filter_reaches_into_the_outfits() {
    let model = inventory();
    let filtered = |filter: &str, whole: bool| {
        with_context(
            filter,
            &[],
            |cx| cx.whole_outfit = whole,
            |cx| names(&outfit_rows(&model, cx)),
        )
    };
    assert_eq!(
        filtered("hat", true),
        ["[Summer]", "Blue shirt", "Hat", "My shape", "Red shirt"]
    );
    assert_eq!(filtered("HAT", false), ["[Summer]", "Hat"]);
    assert_eq!(
        filtered("red", false),
        ["[Office]", "Red shirt", "[Summer]", "Red shirt"]
    );
    assert_eq!(filtered("nothing", true), Vec::<String>::new());
}

/// What is worn stands under its headings, clothing outermost first with a row
/// for every empty slot, and the folder link is no item.
#[test]
fn what_is_worn_is_listed_by_category() {
    let model = inventory();
    let rows = with_context("", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(
        names(&rows),
        ["Hat", "Blue shirt", "Red shirt", "My shape"],
        "attachments, clothing, body parts"
    );
    let headings: Vec<&str> = rows
        .iter()
        .filter(|row| matches!(row.key, AppearanceRowKey::Heading(_)))
        .map(|row| row.text.as_str())
        .collect();
    assert_eq!(
        headings,
        [
            "appearance-attachments (1)",
            "appearance-clothing (2)",
            "appearance-body-parts (1)",
        ]
    );
    let empty = |rows: &[AppearanceRow]| {
        rows.iter()
            .filter(|row| matches!(row.key, AppearanceRowKey::Empty(_)))
            .count()
    };
    assert_eq!(empty(&rows), 12, "every clothing slot but the shirt");
    assert!(
        !rows
            .iter()
            .any(|row| row.key == AppearanceRowKey::Empty(WearableType::Shirt))
    );
    let filtered = with_context("shirt", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(names(&filtered), ["Blue shirt", "Red shirt"]);
    assert_eq!(empty(&filtered), 0);
}

/// Links whose own type says only that they are links are listed by what they
/// name.
#[test]
fn a_worn_link_is_listed_by_what_it_names() {
    let mut model = inventory();
    let links: Vec<ItemInfo> = worn_summer()
        .into_iter()
        .map(|link| ItemInfo {
            inv_type: InventoryType::Other(24),
            ..link
        })
        .collect();
    model.set_items(folder_key(COF), &links);
    let rows = with_context("", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(names(&rows), ["Hat", "Blue shirt", "Red shirt", "My shape"]);
}

/// A worn link whose item is not fetched is listed under its own name.
#[test]
fn a_worn_link_without_its_item_keeps_its_name() {
    let mut model = inventory();
    let mut links = worn_summer();
    let gone = wearable(0x99, "Unfetched pants", WearableType::Pants);
    links.push(link(0x45, COF, &gone, "@500"));
    model.set_items(folder_key(COF), &links);
    let rows = with_context("", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    let row = rows.iter().find(|row| row.name == "Unfetched pants");
    assert_eq!(row.map(|row| row.target), Some(None));
}

/// Add More lists the originals by slot and name, without links, the Trash or
/// what cannot be worn, and narrows by type.
#[test]
fn add_more_lists_what_can_be_worn() {
    let mut model = inventory();
    model.set_items(
        folder_key(TRASH),
        &[item(0x90, TRASH, "Old hat", InventoryType::Object)],
    );
    let listed = |choice: AddFilter| {
        with_context("", &[], |_cx| {}, |cx| names(&add_rows(&model, choice, cx)))
    };
    assert_eq!(
        listed(AddFilter::All),
        ["My shape", "Tall shape", "Blue shirt", "Red shirt", "Hat"]
    );
    assert_eq!(listed(AddFilter::Clothing), ["Blue shirt", "Red shirt"]);
    assert_eq!(listed(AddFilter::BodyParts), ["My shape", "Tall shape"]);
    assert_eq!(listed(AddFilter::Objects), ["Hat"]);
    assert_eq!(
        listed(AddFilter::Slot(WearableType::Shape)),
        ["My shape", "Tall shape"]
    );
    assert_eq!(
        listed(AddFilter::Slot(WearableType::Pants)),
        Vec::<String>::new()
    );
}

/// The copied list is the item names, a line each, without the headings.
#[test]
fn the_copied_list_is_names_only() {
    let model = inventory();
    let rows = with_context("", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(
        clipboard_text(&rows),
        "Hat\nBlue shirt\nRed shirt\nMy shape"
    );
    assert_eq!(original(BLUE_SHIRT).folder_id, folder_key(CLOTHING));
}

/// Only a worn clothing layer can move, and only past another of its slot,
/// whether or not a filter hides that one.
#[test]
fn a_layer_moves_only_past_another() {
    let model = inventory();
    let movable = |rows: &[AppearanceRow]| -> Vec<(String, bool, bool)> {
        rows.iter()
            .filter(|row| row.can_move_out || row.can_move_in)
            .map(|row| (row.name.clone(), row.can_move_out, row.can_move_in))
            .collect()
    };
    let blue = ("Blue shirt".to_owned(), false, true);
    let red = ("Red shirt".to_owned(), true, false);
    let rows = with_context("", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(movable(&rows), [blue, red.clone()]);
    let filtered = with_context("red", &[], |_cx| {}, |cx| wearing_rows(&model, cx));
    assert_eq!(movable(&filtered), [red]);
    let saved = with_context("", &[SUMMER], |_cx| {}, |cx| outfit_rows(&model, cx));
    assert_eq!(movable(&saved), []);
}
