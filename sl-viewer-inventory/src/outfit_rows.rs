//! The rows of the Appearance window's three lists, as pure functions of the
//! inventory: the saved outfits (`LLOutfitsList`), what is worn now by
//! category (`LLCOFWearables`), and the items that can be added
//! (`LLPanelOutfitEdit`'s *Add More*). The window is
//! [`crate::outfit_floater`].

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use sl_client_bevy::{
    FolderInfo, FolderType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo, WearableType,
};

use crate::inventory::{InventoryModel, item_glyph};
use crate::inventory_actions::{
    CofLink, cof_links_with_slots, is_attachment_item, is_outfit_item, is_worn, wearable_type_of,
};
use crate::outfits::{base_outfit, clothing_slot, is_item_link, link_targets, slot_layers};

/// The indent of an item below its outfit or heading: two em spaces.
const INDENT: &str = "\u{2003}\u{2003}";

/// Every wearable slot, in wire order: body parts, then clothing.
pub(crate) const SLOTS: [WearableType; 17] = [
    WearableType::Shape,
    WearableType::Skin,
    WearableType::Hair,
    WearableType::Eyes,
    WearableType::Shirt,
    WearableType::Pants,
    WearableType::Shoes,
    WearableType::Socks,
    WearableType::Jacket,
    WearableType::Gloves,
    WearableType::Undershirt,
    WearableType::Underpants,
    WearableType::Skirt,
    WearableType::Alpha,
    WearableType::Tattoo,
    WearableType::Physics,
    WearableType::Universal,
];

/// The Fluent key of a slot's name.
pub(crate) const fn slot_key(slot: WearableType) -> &'static str {
    match slot {
        WearableType::Shape => "appearance-type-shape",
        WearableType::Skin => "appearance-type-skin",
        WearableType::Hair => "appearance-type-hair",
        WearableType::Eyes => "appearance-type-eyes",
        WearableType::Shirt => "appearance-type-shirt",
        WearableType::Pants => "appearance-type-pants",
        WearableType::Shoes => "appearance-type-shoes",
        WearableType::Socks => "appearance-type-socks",
        WearableType::Jacket => "appearance-type-jacket",
        WearableType::Gloves => "appearance-type-gloves",
        WearableType::Undershirt => "appearance-type-undershirt",
        WearableType::Underpants => "appearance-type-underpants",
        WearableType::Skirt => "appearance-type-skirt",
        WearableType::Alpha => "appearance-type-alpha",
        WearableType::Tattoo => "appearance-type-tattoo",
        WearableType::Physics => "appearance-type-physics",
        _other => "appearance-type-universal",
    }
}

/// What a row stands for; it keeps the selection across a rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppearanceRowKey {
    /// A saved outfit.
    Outfit(InventoryFolderKey),
    /// An item or a link, by its own id.
    Item(InventoryKey),
    /// A category's heading, by its Fluent key.
    Heading(&'static str),
    /// A clothing slot with nothing in it.
    Empty(WearableType),
}

/// One row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppearanceRow {
    /// What the row stands for.
    pub(crate) key: AppearanceRowKey,
    /// The outfit's or item's own name; empty for the other rows.
    pub(crate) name: String,
    /// The cell's text.
    pub(crate) text: String,
    /// The item the row stands for, a link resolved to what it names.
    pub(crate) target: Option<InventoryKey>,
    /// Whether it is worn: the item, or the outfit put on last.
    pub(crate) worn: bool,
    /// Whether it is a worn clothing layer with another over it, so that it
    /// can move outward.
    pub(crate) can_move_out: bool,
    /// Whether it is a worn clothing layer with another under it, so that it
    /// can move inward.
    pub(crate) can_move_in: bool,
}

/// What the lists are built from beside the inventory.
pub(crate) struct RowContext<'a> {
    /// The filter; any case, blank for none.
    pub(crate) filter: &'a str,
    /// Whether an outfit is listed whole when only some of it matches the
    /// filter.
    pub(crate) whole_outfit: bool,
    /// Whether the outfits are sorted newest first rather than by name.
    pub(crate) newest_first: bool,
    /// The outfits shown with their contents.
    pub(crate) expanded: &'a HashSet<InventoryFolderKey>,
    /// The attachments worn now.
    pub(crate) worn_attachments: &'a HashSet<InventoryKey>,
    /// The text of a Fluent key.
    pub(crate) text: &'a dyn Fn(&str) -> String,
}

impl RowContext<'_> {
    /// Whether `name` matches the filter.
    fn matches(&self, name: &str) -> bool {
        let filter = self.filter.trim().to_lowercase();
        filter.is_empty() || name.to_lowercase().contains(&filter)
    }

    /// The row of `item`, which names `target`; `mark` adds the worn mark.
    fn item_row(
        &self,
        model: &InventoryModel,
        item: &ItemInfo,
        target: Option<&ItemInfo>,
        mark: bool,
    ) -> AppearanceRow {
        let shown = target.unwrap_or(item);
        let worn = is_item_worn(model, item, target, self.worn_attachments);
        let glyph = item_glyph(shown.inv_type, shown.flags);
        let suffix = if worn && mark {
            format!(" {}", (self.text)("appearance-worn"))
        } else {
            String::new()
        };
        AppearanceRow {
            key: AppearanceRowKey::Item(item.item_id),
            name: shown.name.clone(),
            text: format!("{INDENT}{glyph} {}{suffix}", shown.name),
            target: target.map(|target| target.item_id),
            worn,
            can_move_out: false,
            can_move_in: false,
        }
    }
}

/// Whether `item`, resolved to `target` when it is a link, is worn.
pub(crate) fn is_item_worn(
    model: &InventoryModel,
    item: &ItemInfo,
    target: Option<&ItemInfo>,
    worn_attachments: &HashSet<InventoryKey>,
) -> bool {
    target.map_or_else(
        || {
            model
                .cof_items()
                .iter()
                .any(|link| is_item_link(item) && link.asset_id == item.asset_id)
        },
        |target| {
            is_worn(
                target,
                model.worn_wearables(),
                model.cof_items(),
                worn_attachments,
            )
        },
    )
}

/// The saved outfits: every outfit folder under My Outfits, at any depth, or
/// anywhere outside the Trash on a grid without that folder.
pub(crate) fn outfit_folders(model: &InventoryModel) -> Vec<&FolderInfo> {
    let trash = model.folder_by_type(FolderType::Trash);
    let Some(top) = model
        .folder_by_type(FolderType::MyOutfits)
        .or_else(|| model.agent_root())
    else {
        return Vec::new();
    };
    model
        .subtree_folders(top)
        .into_iter()
        .filter_map(|folder| model.folder_info(folder))
        .filter(|info| info.folder_type == FolderType::Outfit)
        .filter(|info| !trash.is_some_and(|trash| model.is_within(info.folder_id, trash)))
        .collect()
}

/// `items` with what each names, the links resolved.
fn resolved<'model>(
    model: &'model InventoryModel,
    items: &'model [ItemInfo],
) -> Vec<(&'model ItemInfo, Option<&'model ItemInfo>)> {
    let targets = link_targets(model, items);
    items
        .iter()
        .map(|item| {
            let target = if is_item_link(item) {
                targets.get(&item.asset_id).copied()
            } else {
                Some(item)
            };
            (item, target)
        })
        .collect()
}

/// The saved outfits' rows: each outfit, followed by its contents while it is
/// expanded or a filter is set. An outfit is hidden when neither its name nor
/// anything in it matches.
pub(crate) fn outfit_rows(model: &InventoryModel, cx: &RowContext<'_>) -> Vec<AppearanceRow> {
    let base = base_outfit(model).map(|info| info.folder_id);
    let filtering = !cx.filter.trim().is_empty();
    let mut outfits = outfit_folders(model);
    if cx.newest_first {
        outfits.sort_by_cached_key(|info| {
            let newest = model
                .loaded_items_of(info.folder_id)
                .iter()
                .map(|item| item.creation_date)
                .max();
            (Reverse(newest), info.name.to_lowercase())
        });
    } else {
        outfits.sort_by_cached_key(|info| info.name.to_lowercase());
    }
    let mut rows = Vec::new();
    for outfit in outfits {
        let open = filtering || cx.expanded.contains(&outfit.folder_id);
        let name_matches = cx.matches(&outfit.name);
        let mut items = Vec::new();
        if open {
            for (item, target) in resolved(model, model.loaded_items_of(outfit.folder_id)) {
                let shown = target.unwrap_or(item);
                if is_outfit_item(shown) || shown.inv_type == InventoryType::Gesture {
                    items.push(cx.item_row(model, item, target, true));
                }
            }
            items.sort_by_cached_key(|row| row.name.to_lowercase());
        }
        let item_matches = items.iter().any(|row| cx.matches(&row.name));
        if filtering && !name_matches && !item_matches {
            continue;
        }
        if filtering && !cx.whole_outfit {
            items.retain(|row| cx.matches(&row.name));
        }
        let worn = base == Some(outfit.folder_id);
        let arrow = if open { "\u{25be}" } else { "\u{25b8}" };
        let suffix = if worn {
            format!(" {}", (cx.text)("appearance-worn"))
        } else {
            String::new()
        };
        rows.push(AppearanceRow {
            key: AppearanceRowKey::Outfit(outfit.folder_id),
            name: outfit.name.clone(),
            text: format!("{arrow} {}{suffix}", outfit.name),
            target: None,
            worn,
            can_move_out: false,
            can_move_in: false,
        });
        rows.extend(items);
    }
    rows
}

/// What is worn now, by category: attachments and gestures by name, clothing
/// by slot from the outermost layer to the innermost with a row for each empty
/// slot, and body parts by name. A filter leaves out the empty slots.
pub(crate) fn wearing_rows(model: &InventoryModel, cx: &RowContext<'_>) -> Vec<AppearanceRow> {
    let links: Vec<CofLink> = cof_links_with_slots(model)
        .into_iter()
        .filter(|(link, _slot)| is_item_link(link))
        .collect();
    let targets = link_targets(model, links.iter().map(|(link, _slot)| link));
    let row_of =
        |link: &ItemInfo| cx.item_row(model, link, targets.get(&link.asset_id).copied(), false);
    let filtering = !cx.filter.trim().is_empty();
    let by_name = |wanted: &dyn Fn(&CofLink) -> bool| {
        let mut rows: Vec<AppearanceRow> = links
            .iter()
            .filter(|link| wanted(link))
            .map(|(link, _slot)| row_of(link))
            .filter(|row| cx.matches(&row.name))
            .collect();
        rows.sort_by_cached_key(|row| row.name.to_lowercase());
        rows
    };
    // What a link is, its target says (`LLViewerInventoryItem::getInventoryType`):
    // a grid may state only that it is a link.
    let named = |link: &ItemInfo| targets.get(&link.asset_id).copied().unwrap_or(link).clone();
    let attachments = by_name(&|(link, _slot)| {
        let item = named(link);
        is_attachment_item(&item) || item.inv_type == InventoryType::Gesture
    });
    let body_parts =
        by_name(&|(link, slot)| slot.is_none() && named(link).inv_type == InventoryType::Wearable);

    let mut clothing = Vec::new();
    let mut worn_layers = 0_usize;
    for slot in SLOTS.into_iter().filter(|slot| !slot.is_body_part()) {
        let layers = slot_layers(&links, slot);
        let innermost = layers.first().map(|link| link.item_id);
        let outermost = layers.last().map(|link| link.item_id);
        let rows: Vec<AppearanceRow> = layers
            .into_iter()
            .rev()
            .map(|link| AppearanceRow {
                can_move_out: outermost != Some(link.item_id),
                can_move_in: innermost != Some(link.item_id),
                ..row_of(link)
            })
            .filter(|row| cx.matches(&row.name))
            .collect();
        worn_layers = worn_layers.saturating_add(rows.len());
        if rows.is_empty() && !filtering {
            clothing.push(AppearanceRow {
                key: AppearanceRowKey::Empty(slot),
                name: String::new(),
                text: format!(
                    "{INDENT}{}: {}",
                    (cx.text)(slot_key(slot)),
                    (cx.text)("appearance-slot-empty")
                ),
                target: None,
                worn: false,
                can_move_out: false,
                can_move_in: false,
            });
        }
        clothing.extend(rows);
    }

    let mut out = Vec::new();
    for (key, count, rows) in [
        ("appearance-attachments", attachments.len(), attachments),
        ("appearance-clothing", worn_layers, clothing),
        ("appearance-body-parts", body_parts.len(), body_parts),
    ] {
        out.push(AppearanceRow {
            key: AppearanceRowKey::Heading(key),
            name: String::new(),
            text: format!("{} ({count})", (cx.text)(key)),
            target: None,
            worn: false,
            can_move_out: false,
            can_move_in: false,
        });
        out.extend(rows);
    }
    out
}

/// What *Add More* lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AddFilter {
    /// Everything that can be worn.
    All,
    /// Clothing of any slot.
    Clothing,
    /// Body parts of any slot.
    BodyParts,
    /// Objects.
    Objects,
    /// The wearables of one slot.
    Slot(WearableType),
}

impl AddFilter {
    /// Every choice, in the order the window offers them.
    pub(crate) fn all() -> Vec<Self> {
        [Self::All, Self::Clothing, Self::BodyParts, Self::Objects]
            .into_iter()
            .chain(SLOTS.into_iter().map(Self::Slot))
            .collect()
    }

    /// The choice's Fluent key.
    pub(crate) const fn label_key(self) -> &'static str {
        match self {
            Self::All => "appearance-add-all",
            Self::Clothing => "appearance-clothing",
            Self::BodyParts => "appearance-body-parts",
            Self::Objects => "appearance-add-objects",
            Self::Slot(slot) => slot_key(slot),
        }
    }

    /// Whether the choice lists `item`.
    fn takes(self, item: &ItemInfo) -> bool {
        let slot = (item.inv_type == InventoryType::Wearable).then(|| wearable_type_of(item));
        match self {
            Self::All => true,
            Self::Clothing => clothing_slot(item).is_some(),
            Self::BodyParts => slot.is_some_and(WearableType::is_body_part),
            Self::Objects => is_attachment_item(item),
            Self::Slot(wanted) => slot == Some(wanted),
        }
    }
}

/// The items that can be added to the outfit: the agent's own wearables and
/// objects `choice` takes, outside the Trash and the Marketplace Listings and
/// without links, by slot and name, the objects last.
pub(crate) fn add_rows(
    model: &InventoryModel,
    choice: AddFilter,
    cx: &RowContext<'_>,
) -> Vec<AppearanceRow> {
    let trash = model.folder_by_type(FolderType::Trash);
    let mut offered: HashMap<InventoryFolderKey, bool> = HashMap::new();
    let mut items: Vec<&ItemInfo> = model
        .all_loaded_items()
        .filter(|item| !crate::inventory_drag::is_link(item))
        .filter(|item| is_outfit_item(item) && choice.takes(item) && cx.matches(&item.name))
        .filter(|item| {
            let folder = item.folder_id;
            *offered.entry(folder).or_insert_with(|| {
                !model.is_library(folder)
                    && !trash.is_some_and(|trash| model.is_within(folder, trash))
                    && !crate::marketplace::dest_in_listings(model, folder)
            })
        })
        .collect();
    items.sort_by_cached_key(|item| {
        let slot = if item.inv_type == InventoryType::Wearable {
            wearable_type_of(item).to_code()
        } else {
            u8::MAX
        };
        (slot, item.name.to_lowercase())
    });
    items
        .into_iter()
        .map(|item| cx.item_row(model, item, Some(item), true))
        .collect()
}

/// The names of the items among `rows`, a line each (*Copy outfit list to
/// clipboard*).
pub(crate) fn clipboard_text(rows: &[AppearanceRow]) -> String {
    rows.iter()
        .filter(|row| matches!(row.key, AppearanceRowKey::Item(_)))
        .map(|row| row.name.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
