//! **Outfits**: what an outfit folder holds, wearing one, and saving what is
//! worn as one — the reference's `LLAppearanceMgr`, over the inventory model.
//!
//! An outfit is a folder of **links**: each names a wearable, an attachment or
//! a gesture kept elsewhere, and a clothing layer's link carries its place in
//! the stack as its description's ordering token. What is worn now is the
//! Current Outfit Folder, a folder of the same shape which also holds one
//! *folder* link, naming the saved outfit it was put on from (the reference's
//! base outfit, `base_outfit`).
//!
//! - `outfit_pieces` resolves a folder's links to the items they name, in
//!   layer order; every wear goes through it, since the grid is asked to wear
//!   an item, never a link.
//! - `replace_outfit`, `add_to_outfit` and `remove_from_outfit` change
//!   what is worn, and keep the Current Outfit Folder in step.
//! - `is_outfit_dirty` says whether what is worn still is the saved outfit
//!   (`updateIsDirty`), `save_commands` writes it back
//!   (`updateBaseOutfit`), and `base_link_commands` names another one.
//! - `move_layer_commands` moves a clothing layer within its slot
//!   (`moveWearable`).
//!
//! Differences from the reference, on purpose: the dirty check compares what
//! the links name and how the clothing is layered, not the links' names and
//! descriptions, so another viewer's spelling of the same outfit is not a
//! change; and a save sends only the links that differ rather than replacing
//! all of them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    ASSET_CODE_LINK, ASSET_CODE_LINK_FOLDER, AgentKey, AssetType, Command, FolderInfo, FolderState,
    FolderType, InventoryFolderKey, InventoryItemOrFolderKey, InventoryKey, InventoryType,
    ItemInfo, NewInventoryLink, SlCommand, TransactionId, Uuid, WearableType,
};

use crate::intents::ActivateGesturesOfOutfit;
use crate::inventory::InventoryModel;
use crate::inventory_actions::{
    CofLink, activate_outfit_gestures, cof_gestures, cof_links_with_slots, cof_order_description,
    is_attachment_item, is_outfit_item, is_worn, linked_item, outfit_add_commands,
    outfit_remove_commands, outfit_replace_commands, parse_order_token, wearable_type_of,
    write_cof_commands,
};

/// Whether `item` is a link to an item (`AT_LINK`), not to a folder.
#[must_use]
pub fn is_item_link(item: &ItemInfo) -> bool {
    item.asset_type == AssetType::Other(ASSET_CODE_LINK)
}

/// Whether `item` is a link to a folder (`AT_LINK_FOLDER`).
fn is_folder_link(item: &ItemInfo) -> bool {
    item.asset_type == AssetType::Other(ASSET_CODE_LINK_FOLDER)
}

/// The clothing slot `item` is a layer of, or `None` for anything but clothing.
pub(crate) fn clothing_slot(item: &ItemInfo) -> Option<WearableType> {
    (item.inv_type == InventoryType::Wearable)
        .then(|| wearable_type_of(item))
        .filter(|slot| !slot.is_body_part())
}

/// Whether an outfit can hold `item`: something worn, or a gesture.
fn is_outfit_piece(item: &ItemInfo) -> bool {
    is_outfit_item(item) || item.inv_type == InventoryType::Gesture
}

/// The items the links among `items` name, by their id, as far as the inventory
/// holds them. One pass over the inventory, however many links there are.
pub(crate) fn link_targets<'model, 'items>(
    model: &'model InventoryModel,
    items: impl IntoIterator<Item = &'items ItemInfo>,
) -> HashMap<Uuid, &'model ItemInfo> {
    let wanted: HashSet<Uuid> = items
        .into_iter()
        .filter(|item| is_item_link(item))
        .map(|link| link.asset_id)
        .collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    model
        .all_loaded_items()
        .filter(|item| wanted.contains(&item.item_id.uuid()))
        .map(|item| (item.item_id.uuid(), item))
        .collect()
}

/// What `items` put on, the links among them resolved to the items they name:
/// each item once, one body part per slot, and each slot's clothing from the
/// innermost layer to the outermost. A link whose target the inventory does
/// not hold is left out.
pub(crate) fn resolve_pieces<'items>(
    model: &InventoryModel,
    items: impl IntoIterator<Item = &'items ItemInfo>,
) -> Vec<ItemInfo> {
    let items: Vec<&ItemInfo> = items.into_iter().collect();
    let targets = link_targets(model, items.iter().copied());
    let mut pieces: Vec<(u32, ItemInfo)> = Vec::new();
    for item in items {
        let target = if is_item_link(item) {
            targets.get(&item.asset_id).copied()
        } else {
            Some(item)
        };
        let Some(target) = target.filter(|target| is_outfit_piece(target)) else {
            continue;
        };
        let slot = (target.inv_type == InventoryType::Wearable).then(|| wearable_type_of(target));
        let taken = pieces.iter().any(|(_layer, known)| {
            known.item_id == target.item_id
                || slot.is_some_and(|slot| {
                    slot.is_body_part()
                        && known.inv_type == InventoryType::Wearable
                        && wearable_type_of(known) == slot
                })
        });
        if taken {
            continue;
        }
        let layer = is_item_link(item)
            .then(|| parse_order_token(&item.description))
            .flatten()
            .map_or(u32::MAX, |(_code, layer)| layer);
        pieces.push((layer, target.clone()));
    }
    pieces.sort_by_key(|(layer, piece)| {
        clothing_slot(piece).map_or((0, 0), |slot| (slot.to_code(), *layer))
    });
    pieces.into_iter().map(|(_layer, piece)| piece).collect()
}

/// What the outfit folder `folder` puts on, its sub-folders included (see
/// [`resolve_pieces`]).
pub(crate) fn outfit_pieces(model: &InventoryModel, folder: InventoryFolderKey) -> Vec<ItemInfo> {
    resolve_pieces(model, model.subtree_items(folder))
}

/// Whether the inventory holds the contents of `folder`.
pub(crate) fn is_loaded(model: &InventoryModel, folder: InventoryFolderKey) -> bool {
    model
        .folder_info(folder)
        .is_some_and(|info| matches!(info.state, FolderState::Loaded { .. }))
}

/// Whether every link in `folder` names an item the inventory holds.
pub(crate) fn links_resolve(model: &InventoryModel, folder: InventoryFolderKey) -> bool {
    let items = model.subtree_items(folder);
    let targets = link_targets(model, items.iter().copied());
    items
        .into_iter()
        .filter(|item| is_item_link(item))
        .all(|link| targets.contains_key(&link.asset_id))
}

// ---------------------------------------------------------------------------
// The saved outfit what is worn came from.
// ---------------------------------------------------------------------------

/// The saved outfit that was put on (`getBaseOutfitLink`): the outfit folder
/// the Current Outfit Folder links, unless it was thrown away.
pub(crate) fn base_outfit(model: &InventoryModel) -> Option<&FolderInfo> {
    let trash = model.folder_by_type(FolderType::Trash);
    model
        .cof_items()
        .iter()
        .filter(|link| is_folder_link(link))
        .filter_map(|link| model.folder_info(InventoryFolderKey::from(link.asset_id)))
        .find(|folder| {
            folder.folder_type == FolderType::Outfit
                && !trash.is_some_and(|trash| model.is_within(folder.folder_id, trash))
        })
}

/// The commands that make `base` the outfit the Current Outfit Folder names,
/// or that make it name none (`createBaseOutfitLink` / `purgeBaseOutfitLink`).
pub(crate) fn base_link_commands(
    cof: Option<InventoryFolderKey>,
    cof_items: &[ItemInfo],
    base: Option<(InventoryFolderKey, &str)>,
) -> Vec<Command> {
    let Some(cof) = cof else {
        return Vec::new();
    };
    let names = |link: &ItemInfo| base.is_some_and(|(folder, _)| link.asset_id == folder.uuid());
    let stale: Vec<InventoryKey> = cof_items
        .iter()
        .filter(|link| is_folder_link(link) && !names(link))
        .map(|link| link.item_id)
        .collect();
    let mut out = Vec::new();
    if !stale.is_empty() {
        out.push(Command::RemoveInventoryItems(stale));
    }
    if let Some((folder, name)) = base
        && !cof_items
            .iter()
            .any(|link| is_folder_link(link) && names(link))
    {
        out.push(Command::LinkInventoryItem(NewInventoryLink {
            folder_id: cof,
            linked_id: InventoryItemOrFolderKey::Folder(folder),
            link_type: AssetType::Other(ASSET_CODE_LINK_FOLDER),
            inv_type: InventoryType::Category,
            name: name.to_owned(),
            description: String::new(),
        }));
    }
    out
}

/// What makes two outfits the same: the items, and each slot's clothing in
/// layer order.
type Signature = (BTreeSet<Uuid>, BTreeMap<u8, Vec<Uuid>>);

/// The [`Signature`] of the outfit `items` make up.
fn signature<'items>(
    model: &InventoryModel,
    items: impl IntoIterator<Item = &'items ItemInfo>,
) -> Signature {
    let mut signature = Signature::default();
    for piece in resolve_pieces(model, items) {
        match clothing_slot(&piece) {
            Some(slot) => signature
                .1
                .entry(slot.to_code())
                .or_default()
                .push(piece.item_id.uuid()),
            None => {
                signature.0.insert(piece.item_id.uuid());
            }
        }
    }
    signature
}

/// Whether what is worn has changed since the saved outfit it came from
/// (`updateIsDirty`): never without one, nor before both are fetched.
pub(crate) fn is_outfit_dirty(model: &InventoryModel) -> bool {
    let (Some(base), Some(cof)) = (base_outfit(model), model.cof_key()) else {
        return false;
    };
    is_loaded(model, base.folder_id)
        && is_loaded(model, cof)
        && signature(model, model.cof_items())
            != signature(model, model.loaded_items_of(base.folder_id))
}

// ---------------------------------------------------------------------------
// Layers.
// ---------------------------------------------------------------------------

/// The links among `links` that are layers of `slot`, from the innermost layer
/// to the outermost: by their tokens, one without a token last, and otherwise
/// as listed.
pub(crate) fn slot_layers(links: &[CofLink], slot: WearableType) -> Vec<&ItemInfo> {
    let mut layers: Vec<&ItemInfo> = links
        .iter()
        .filter(|(link, link_slot)| is_item_link(link) && *link_slot == Some(slot))
        .map(|(link, _slot)| link)
        .collect();
    layers.sort_by_key(|link| {
        parse_order_token(&link.description).map_or(u32::MAX, |(_code, layer)| layer)
    });
    layers
}

/// Which way a clothing layer moves in its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerMove {
    /// Further from the body: over the layer above it.
    Outward,
    /// Closer to the body: under the layer below it.
    Inward,
}

/// The commands that swap the clothing layer the Current Outfit Folder link
/// `link` stands for with its neighbour (`LLAppearanceMgr::moveWearable`): the
/// slot's layers are numbered afresh in the new order, and only the links whose
/// token changes are written. None for a link that is no clothing layer or is
/// at that end already.
pub(crate) fn move_layer_commands(
    links: &[CofLink],
    link: InventoryKey,
    direction: LayerMove,
) -> Vec<Command> {
    let Some(slot) = links
        .iter()
        .find(|(known, _slot)| known.item_id == link)
        .and_then(|(_link, slot)| *slot)
    else {
        return Vec::new();
    };
    let mut layers = slot_layers(links, slot);
    let Some(from) = layers.iter().position(|layer| layer.item_id == link) else {
        return Vec::new();
    };
    let to = match direction {
        LayerMove::Outward => from.checked_add(1),
        LayerMove::Inward => from.checked_sub(1),
    };
    let Some(to) = to.filter(|to| *to < layers.len()) else {
        return Vec::new();
    };
    layers.swap(from, to);
    (0_u32..)
        .zip(layers)
        .filter_map(|(layer, link)| {
            let wanted = cof_order_description(slot, layer);
            (link.description != wanted).then(|| describe_link(link, &wanted))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Saving.
// ---------------------------------------------------------------------------

/// The commands that make `folder`, now holding `existing`, the outfit the
/// Current Outfit Folder's `cof_links` describe (`updateBaseOutfit`, and
/// `makeNewOutfitLinks` for a new folder): the worn items' links, each slot's
/// clothing numbered from the innermost layer. Links to anything else go,
/// except a picture's, which is the outfit's image; items that are not links
/// stay.
pub(crate) fn save_commands(
    folder: InventoryFolderKey,
    existing: &[ItemInfo],
    cof_links: &[CofLink],
) -> Vec<Command> {
    // The worn links, once per item, with the description each is saved with.
    let mut links: Vec<&CofLink> = Vec::new();
    for link in cof_links {
        if is_item_link(&link.0)
            && !links
                .iter()
                .any(|known| known.0.asset_id == link.0.asset_id)
        {
            links.push(link);
        }
    }
    links.sort_by_key(|(link, slot)| {
        slot.map_or((u8::MAX, 0), |slot| {
            let layer = parse_order_token(&link.description).map_or(u32::MAX, |(_, layer)| layer);
            (slot.to_code(), layer)
        })
    });
    let mut layers: BTreeMap<u8, u32> = BTreeMap::new();
    let wanted: Vec<(&ItemInfo, String)> = links
        .into_iter()
        .map(|(link, slot)| {
            let description = slot.map_or_else(
                || link.description.clone(),
                |slot| {
                    let layer = layers.entry(slot.to_code()).or_default();
                    let description = cof_order_description(slot, *layer);
                    *layer = layer.saturating_add(1);
                    description
                },
            );
            (link, description)
        })
        .collect();

    let mut removed = Vec::new();
    let mut held: HashSet<Uuid> = HashSet::new();
    let mut out = Vec::new();
    for item in existing {
        if !is_item_link(item) {
            held.insert(item.item_id.uuid());
            continue;
        }
        let wanted_as = wanted
            .iter()
            .find(|(link, _description)| link.asset_id == item.asset_id);
        match wanted_as {
            Some((_link, description)) if held.insert(item.asset_id) => {
                if item.description != *description {
                    out.push(describe_link(item, description));
                }
            }
            None if item.inv_type == InventoryType::Texture => {}
            Some(_) | None => removed.push(item.item_id),
        }
    }
    if !removed.is_empty() {
        out.push(Command::RemoveInventoryItems(removed));
    }
    out.extend(
        wanted
            .into_iter()
            .filter(|(link, _description)| !held.contains(&link.asset_id))
            .map(|(link, description)| {
                item_link(
                    folder,
                    InventoryKey::from(link.asset_id),
                    link.inv_type,
                    &link.name,
                    description,
                )
            }),
    );
    out
}

/// The command that gives the link `link` the description `description`.
fn describe_link(link: &ItemInfo, description: &str) -> Command {
    let mut updated = link.clone();
    description.clone_into(&mut updated.description);
    Command::UpdateInventoryItem {
        item: Box::new(crate::inventory_properties::to_wire_item(&updated)),
        transaction_id: TransactionId::from(Uuid::nil()),
    }
}

/// The command that links the item `target` into `folder`.
pub(crate) fn item_link(
    folder: InventoryFolderKey,
    target: InventoryKey,
    inv_type: InventoryType,
    name: &str,
    description: String,
) -> Command {
    Command::LinkInventoryItem(NewInventoryLink {
        folder_id: folder,
        linked_id: InventoryItemOrFolderKey::Item(target),
        link_type: AssetType::Other(ASSET_CODE_LINK),
        inv_type,
        name: name.to_owned(),
        description,
    })
}

// ---------------------------------------------------------------------------
// Wearing.
// ---------------------------------------------------------------------------

/// What a whole-outfit wear needs to know about the wearer beside the
/// inventory: the attachments and gestures it has on now, and who it is.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OutfitWearer<'a> {
    /// The inventory item ids of the attachments worn now.
    pub(crate) worn_attachments: &'a HashSet<InventoryKey>,
    /// The inventory item ids of the gestures active now.
    pub(crate) active_gestures: &'a HashSet<InventoryKey>,
    /// Our own agent, the owner the attachment requests name.
    pub(crate) own_agent: Option<AgentKey>,
}

/// The commands that take the `removed` items' links out of the Current Outfit
/// Folder and put the `pieces` in: each slot's clothing becomes what stays of
/// it with the pieces on top, in their order, numbered from the innermost
/// layer. Attachments are not linked here but when their object arrives.
pub(crate) fn cof_rewrite_commands(
    cof: Option<InventoryFolderKey>,
    links: &[CofLink],
    removed: &[InventoryKey],
    pieces: &[ItemInfo],
) -> Vec<Command> {
    let Some(cof) = cof else {
        return Vec::new();
    };
    let names = |link: &ItemInfo, item: InventoryKey| link.asset_id == item.uuid();
    let is_removed =
        |link: &ItemInfo| is_item_link(link) && removed.iter().any(|removed| names(link, *removed));
    let mut out = Vec::new();
    let gone: Vec<InventoryKey> = links
        .iter()
        .filter(|(link, _slot)| is_removed(link))
        .map(|(link, _slot)| link.item_id)
        .collect();
    if !gone.is_empty() {
        out.push(Command::RemoveInventoryItems(gone));
    }
    let staying: Vec<&CofLink> = links
        .iter()
        .filter(|(link, _slot)| !is_removed(link))
        .collect();

    let slots: BTreeSet<u8> = links
        .iter()
        .filter(|(link, _slot)| is_removed(link))
        .filter_map(|(_link, slot)| *slot)
        .chain(pieces.iter().filter_map(clothing_slot))
        .map(WearableType::to_code)
        .collect();
    for code in slots {
        let slot = WearableType::from_code(code);
        let on_top: Vec<&ItemInfo> = pieces
            .iter()
            .filter(|piece| clothing_slot(piece) == Some(slot))
            .collect();
        let mut below: Vec<&ItemInfo> = staying
            .iter()
            .filter(|(link, link_slot)| {
                *link_slot == Some(slot) && !on_top.iter().any(|piece| names(link, piece.item_id))
            })
            .map(|(link, _slot)| link)
            .collect();
        below.sort_by_key(|link| {
            parse_order_token(&link.description).map_or(u32::MAX, |(_code, layer)| layer)
        });
        let mut layer = 0_u32;
        for link in below {
            let wanted = cof_order_description(slot, layer);
            if link.description != wanted {
                out.push(describe_link(link, &wanted));
            }
            layer = layer.saturating_add(1);
        }
        for piece in on_top {
            let wanted = cof_order_description(slot, layer);
            match staying
                .iter()
                .find(|(link, _slot)| names(link, piece.item_id))
            {
                Some((link, _slot)) if link.description != wanted => {
                    out.push(describe_link(link, &wanted));
                }
                Some(_linked) => {}
                None => out.push(item_link(
                    cof,
                    piece.item_id,
                    piece.inv_type,
                    &piece.name,
                    wanted,
                )),
            }
            layer = layer.saturating_add(1);
        }
    }
    out.extend(
        pieces
            .iter()
            .filter(|piece| clothing_slot(piece).is_none() && !is_attachment_item(piece))
            .filter(|piece| {
                !staying
                    .iter()
                    .any(|(link, _slot)| names(link, piece.item_id))
            })
            .map(|piece| {
                item_link(
                    cof,
                    piece.item_id,
                    piece.inv_type,
                    &piece.name,
                    String::new(),
                )
            }),
    );
    out
}

/// The items the Current Outfit Folder links that putting on `pieces` instead
/// takes off: everything the outfit does not hold, but for a body part of a
/// slot it has none for, which stays on.
pub(crate) fn dropped_by_replace(model: &InventoryModel, pieces: &[ItemInfo]) -> Vec<InventoryKey> {
    model
        .cof_items()
        .iter()
        .filter(|link| is_item_link(link))
        .filter_map(|link| linked_item(model, link))
        .filter(|worn| !pieces.iter().any(|piece| piece.item_id == worn.item_id))
        .filter(|worn| {
            let slot = wearable_type_of(worn);
            worn.inv_type != InventoryType::Wearable
                || !slot.is_body_part()
                || pieces.iter().any(|piece| {
                    piece.inv_type == InventoryType::Wearable && wearable_type_of(piece) == slot
                })
        })
        .map(|worn| worn.item_id)
        .collect()
}

/// The gestures among `pieces`.
fn gestures_of(pieces: &[ItemInfo]) -> Vec<ItemInfo> {
    pieces
        .iter()
        .filter(|piece| piece.inv_type == InventoryType::Gesture)
        .cloned()
        .collect()
}

/// Turn off those of `gestures` that are active.
fn turn_off_gestures(
    gestures: impl IntoIterator<Item = InventoryKey>,
    wearer: OutfitWearer<'_>,
    commands: &mut MessageWriter<SlCommand>,
) {
    let item_ids: Vec<InventoryKey> = gestures
        .into_iter()
        .filter(|gesture| wearer.active_gestures.contains(gesture))
        .collect();
    if !item_ids.is_empty() {
        commands.write(SlCommand(Command::DeactivateGestures { item_ids }));
    }
}

/// **Replace the current outfit** with what `folder` holds
/// (`wearInventoryCategoryOnAvatar(…, append = false)`): the wear-set and
/// attachment commands of [`outfit_replace_commands`], the old outfit's
/// gestures turned off, and the Current Outfit Folder rewritten to the new
/// outfit — naming `folder` when it is a saved outfit, and none otherwise —
/// whose gestures are then activated together.
pub(crate) fn replace_outfit(
    model: &InventoryModel,
    folder: InventoryFolderKey,
    wearer: OutfitWearer<'_>,
    commands: &mut MessageWriter<SlCommand>,
    gesture_outfits: &mut MessageWriter<ActivateGesturesOfOutfit>,
) {
    let pieces = outfit_pieces(model, folder);
    let (batch, _now_worn, mut removed) = outfit_replace_commands(
        &pieces,
        model.worn_wearables(),
        model.cof_items(),
        wearer.worn_attachments,
        wearer.own_agent,
    );
    for command in batch {
        commands.write(SlCommand(command));
    }
    let gestures = gestures_of(&pieces);
    turn_off_gestures(
        cof_gestures(model)
            .into_iter()
            .filter(|old| !gestures.iter().any(|new| new.item_id == *old)),
        wearer,
        commands,
    );
    removed.extend(dropped_by_replace(model, &pieces));
    let mut cof_batch = cof_rewrite_commands(
        model.cof_key(),
        &cof_links_with_slots(model),
        &removed,
        &pieces,
    );
    let base = model
        .folder_info(folder)
        .filter(|info| info.folder_type == FolderType::Outfit)
        .map(|info| (folder, info.name.as_str()));
    cof_batch.extend(base_link_commands(model.cof_key(), model.cof_items(), base));
    write_cof_commands(model, cof_batch, commands);
    activate_outfit_gestures(&gestures, gesture_outfits);
}

/// **Add `pieces` to the current outfit** (`append = true`): a body part takes
/// its slot's place, clothing goes on top of its slot's layers, attachments go
/// on beside what is worn, and the gestures are activated together. What is
/// worn already stays where it is.
pub(crate) fn add_to_outfit(
    model: &InventoryModel,
    pieces: &[ItemInfo],
    wearer: OutfitWearer<'_>,
    commands: &mut MessageWriter<SlCommand>,
    gesture_outfits: &mut MessageWriter<ActivateGesturesOfOutfit>,
) {
    let fresh: Vec<ItemInfo> = pieces
        .iter()
        .filter(|piece| {
            piece.inv_type == InventoryType::Gesture
                || !is_worn(
                    piece,
                    model.worn_wearables(),
                    model.cof_items(),
                    wearer.worn_attachments,
                )
        })
        .cloned()
        .collect();
    let (batch, _now_worn) = outfit_add_commands(&fresh, model.worn_wearables(), wearer.own_agent);
    for command in batch {
        commands.write(SlCommand(command));
    }
    let links = cof_links_with_slots(model);
    // The body parts that make way.
    let replaced: Vec<InventoryKey> = fresh
        .iter()
        .filter(|piece| piece.inv_type == InventoryType::Wearable)
        .map(wearable_type_of)
        .filter(|slot| slot.is_body_part())
        .flat_map(|slot| {
            links
                .iter()
                .filter_map(|(link, _slot)| linked_item(model, link))
                .filter(move |worn| {
                    worn.inv_type == InventoryType::Wearable && wearable_type_of(worn) == slot
                })
                .map(|worn| worn.item_id)
                .collect::<Vec<_>>()
        })
        .collect();
    let linked = |piece: &ItemInfo| {
        links
            .iter()
            .any(|(link, _slot)| link.asset_id == piece.item_id.uuid())
    };
    let unlinked: Vec<ItemInfo> = fresh
        .iter()
        .filter(|piece| !linked(piece))
        .cloned()
        .collect();
    write_cof_commands(
        model,
        cof_rewrite_commands(model.cof_key(), &links, &replaced, &unlinked),
        commands,
    );
    activate_outfit_gestures(&gestures_of(&fresh), gesture_outfits);
}

/// **Take `pieces` off** (`takeOffOutfit` / `removeItemsFromAvatar`): the worn
/// clothing and attachments among them, and their gestures; a body part stays
/// on, since an avatar always wears one of each.
pub(crate) fn remove_from_outfit(
    model: &InventoryModel,
    pieces: &[ItemInfo],
    wearer: OutfitWearer<'_>,
    commands: &mut MessageWriter<SlCommand>,
) {
    let (batch, _detached) = outfit_remove_commands(
        pieces,
        model.worn_wearables(),
        model.cof_items(),
        wearer.worn_attachments,
    );
    for command in batch {
        commands.write(SlCommand(command));
    }
    turn_off_gestures(
        gestures_of(pieces)
            .into_iter()
            .map(|gesture| gesture.item_id),
        wearer,
        commands,
    );
    let removed: Vec<InventoryKey> = pieces
        .iter()
        .filter(|piece| {
            piece.inv_type != InventoryType::Wearable || !wearable_type_of(piece).is_body_part()
        })
        .map(|piece| piece.item_id)
        .collect();
    write_cof_commands(
        model,
        cof_rewrite_commands(model.cof_key(), &cof_links_with_slots(model), &removed, &[]),
        commands,
    );
}

/// Whether `item`, or the item it links, can be taken off: worn, and not a
/// body part (`get_can_item_be_worn`'s counterpart for Take Off).
pub(crate) fn can_take_off(
    model: &InventoryModel,
    item: &ItemInfo,
    worn_attachments: &HashSet<InventoryKey>,
) -> bool {
    linked_item(model, item).is_some_and(|target| {
        (is_attachment_item(target) || clothing_slot(target).is_some())
            && is_worn(
                target,
                model.worn_wearables(),
                model.cof_items(),
                worn_attachments,
            )
    })
}

#[cfg(test)]
pub(crate) mod tests;
