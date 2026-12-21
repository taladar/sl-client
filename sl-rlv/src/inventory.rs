//! The shared `#RLV` folder — the inventory a worn object may address by path.
//!
//! RLV's wear commands do not name items. `@attach:outfits/latex=force` names a
//! **folder** under a top-level inventory folder called `#RLV`, and everything
//! wearable in it goes on; `@getinvworn:outfits=2222` asks how much of each
//! folder under `outfits` is worn. Scripts rely on the exact matching rules the
//! reference uses (`rlvinventory.cpp`), so this module reproduces them rather
//! than inventing friendlier ones:
//!
//! - a path is walked one `/`-separated name at a time, each matched
//!   case-insensitively; an exact name wins, and otherwise the first
//!   non-hidden folder whose name *contains* it does
//!   ([`RlvSharedInventory::folder_at`]);
//! - a folder whose name starts with `.` is **hidden** — never listed, never
//!   partially matched, never collected by an `all` command;
//! - a `.(skull)` or `.(nostrip)` folder is **folded**: it is not a folder in
//!   its own right but says "wear my one attachment on the skull" or "never
//!   strip what is in me", and counts as part of its parent. With
//!   `RLVaEnableLegacyNaming` on (the default) the older spellings `(skull)`,
//!   `skull` and `Hat (skull)` fold too ([`is_folded_folder`]);
//! - an attachment says where it goes by ending its name with the point in
//!   parentheses, `Collar (neck)`, or by living in a folded `.(neck)` folder —
//!   which of the two wins depends on whether the item may be modified
//!   ([`attach_point_of_item`]);
//! - a folder whose name starts with `+` (`RestrainedLoveStackWhenFolderBeginsWith`)
//!   is worn *over* what is there rather than replacing it, and one starting
//!   with the replace prefix the other way round.
//!
//! The collector ([`RlvSharedInventory::collect`]) is the reference's
//! `RlvWearableItemCollector`, which decides what a force-wear or `@getinvworn`
//! is about, folder links and folding included. Everything is computed on
//! request from an [`RlvInventorySource`]: the inventory changes under a viewer
//! constantly, and a cached copy would be one more thing to fall out of step.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::locks::NOSTRIP_FLAG;
use crate::query::{
    FOLDER_INVALID_CHAR, FOLDER_PREFIX_HIDDEN, RlvAttachmentPoint, RlvFolderWear,
    RlvFolderWearChild, RlvFolderWearCounts, RlvWearableSlot, SHARED_ROOT_FOLDER,
};
use crate::watchdog::RlvWearAction;

/// The prefix a "give to `#RLV`" offer's folder name starts with
/// (`RLV_PUTINV_PREFIX`, `rlvdefines.h:90`): an object handing over a folder
/// named `#RLV/~collar/keys` asks for it to land at `#RLV/~collar/keys`.
pub const PUT_INV_PREFIX: &str = "#RLV/~";

/// The separator between the folders of a "give to `#RLV`" path
/// (`RLV_PUTINV_SEPARATOR`, `rlvdefines.h:91`).
pub const PUT_INV_SEPARATOR: char = '/';

/// How many names a "give to `#RLV`" path may have, `#RLV` itself included
/// (`RLV_PUTINV_MAXDEPTH`, `rlvdefines.h:92`).
pub const PUT_INV_MAX_DEPTH: usize = 4;

/// The first character of a folder a "give to `#RLV`" offer created, which
/// `@findfolder` never matches (`RLV_FOLDER_PREFIX_PUTINV`, `rlvdefines.h:99`).
pub const FOLDER_PREFIX_PUT_INV: char = '~';

/// How far up an inventory tree any walk here goes before giving up. Second
/// Life's inventory is far shallower; the cap turns a cycle in a consumer's
/// tree into a wrong answer rather than a hang.
const MAX_FOLDER_DEPTH: usize = 128;

// ---------------------------------------------------------------- the source

/// What an inventory item is, as far as wearing it goes.
///
/// For a link this is the kind of what it links to, as the reference's
/// `LLViewerInventoryItem::getType` follows links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RlvItemKind {
    /// A body part (shape, skin, hair, eyes) — exactly one of each is worn.
    BodyPart,
    /// A clothing layer.
    Clothing,
    /// An object, which is worn by attaching it.
    Object,
    /// A gesture, which is "worn" by activating it.
    Gesture,
    /// A link to a folder (`AT_LINK_FOLDER`).
    FolderLink,
    /// Anything else — a notecard, a texture, a script.
    Other,
}

impl RlvItemKind {
    /// Whether an item of this kind can be worn at all
    /// (`RlvForceWear::isWearableItem`, `rlvhelper.h:756`).
    #[must_use]
    pub const fn is_wearable(self) -> bool {
        matches!(
            self,
            Self::BodyPart | Self::Clothing | Self::Object | Self::Gesture
        )
    }
}

/// One inventory item, as the shared-folder rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvInventoryItem {
    /// The item's own id — the link's id, for a link.
    pub id: Uuid,
    /// The folder the item is in.
    pub parent: Uuid,
    /// The item's name — the link's own name, for a link, which the rules
    /// never read.
    pub name: String,
    /// What it is; for a link, what it links to.
    pub kind: RlvItemKind,
    /// What a link points at: the item for an item link, the folder for a
    /// folder link. `None` for an item that is not a link.
    pub link: Option<Uuid>,
    /// The wearable slot of a body part or clothing item.
    pub slot: Option<RlvWearableSlot>,
    /// Whether the agent may modify the item (for a link, the item it links
    /// to), which decides whether its name or its folder names its point.
    pub modifiable: bool,
}

impl RlvInventoryItem {
    /// An item that is not a link, modifiable, with no wearable slot.
    #[must_use]
    pub fn new(id: Uuid, parent: Uuid, name: &str, kind: RlvItemKind) -> Self {
        Self {
            id,
            parent,
            name: name.to_owned(),
            kind,
            link: None,
            slot: None,
            modifiable: true,
        }
    }

    /// This item, as a link to `target`.
    #[must_use]
    pub const fn linking(mut self, target: Uuid) -> Self {
        self.link = Some(target);
        self
    }

    /// This item, worn on `slot`.
    #[must_use]
    pub const fn on_slot(mut self, slot: RlvWearableSlot) -> Self {
        self.slot = Some(slot);
        self
    }

    /// This item, as one the agent may not modify.
    #[must_use]
    pub const fn no_modify(mut self) -> Self {
        self.modifiable = false;
        self
    }

    /// The id of what this item stands for: the target of a link, else the
    /// item itself (`getLinkedUUID`).
    #[must_use]
    pub fn target(&self) -> Uuid {
        self.link.unwrap_or(self.id)
    }

    /// Whether this item is a link.
    #[must_use]
    pub const fn is_link(&self) -> bool {
        self.link.is_some()
    }
}

/// The inventory facts the shared-folder rules need.
///
/// Every answer is about the agent's own inventory right now. Folders and items
/// come back in **inventory order**, which is the order the reference walks
/// them in, and so the order paths and wear requests come out in.
pub trait RlvInventorySource {
    /// The agent's inventory root folder, or `None` before the inventory is
    /// usable.
    fn inventory_root(&self) -> Option<Uuid>;

    /// The name of `folder`, or `None` if it is unknown.
    fn folder_name(&self, folder: Uuid) -> Option<String>;

    /// The parent of `folder`, or `None` for the root or an unknown folder.
    fn folder_parent(&self, folder: Uuid) -> Option<Uuid>;

    /// Whether `folder` is an outfit folder (`FT_OUTFIT`), which a folder link
    /// in `#RLV` may not pull in.
    fn is_outfit_folder(&self, folder: Uuid) -> bool;

    /// The folders directly in `folder`.
    fn child_folders(&self, folder: Uuid) -> Vec<Uuid>;

    /// The items directly in `folder`.
    fn folder_items(&self, folder: Uuid) -> Vec<RlvInventoryItem>;

    /// One item by id, wherever it is.
    fn item(&self, item: Uuid) -> Option<RlvInventoryItem>;

    /// `item` itself and every link to it the source holds, wherever they are
    /// — the folders a folder lock on a worn item is looked for in
    /// (`RlvFolderLocks::getLockedItems`, `rlvlocks.cpp:1050`).
    fn records_of(&self, item: Uuid) -> Vec<RlvInventoryItem>;

    /// Whether `item` — never a link; the caller resolves those — is worn:
    /// attached, worn as a body part or clothing, or active as a gesture
    /// (`RlvForceWear::isWearingItem`, `rlvhelper.cpp:1252`).
    fn is_worn(&self, item: Uuid) -> bool;
}

/// The settings that change how shared folders are read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvSharedSettings {
    /// `RLVaEnableLegacyNaming`: also read `(skull)`, `skull` and
    /// `Hat (skull)` as naming a point, not only `.(skull)`.
    pub legacy_naming: bool,
    /// `RLVaEnableSharedWear`: an attachment that names no point may still be
    /// force-worn, on whatever point it was last worn on.
    pub shared_wear: bool,
    /// `RestrainedLoveStackWhenFolderBeginsWith`: a folder starting with this
    /// is worn over what is there.
    pub wear_add_prefix: String,
    /// `RestrainedLoveReplaceWhenFolderBeginsWith`: a folder starting with this
    /// replaces what is there.
    pub wear_replace_prefix: String,
}

impl Default for RlvSharedSettings {
    /// The reference's defaults (`settings.xml`).
    fn default() -> Self {
        Self {
            legacy_naming: true,
            shared_wear: true,
            wear_add_prefix: "+".to_owned(),
            wear_replace_prefix: String::new(),
        }
    }
}

impl RlvSharedSettings {
    /// These settings with the two prefixes given.
    #[must_use]
    pub fn with_prefixes(mut self, add: &str, replace: &str) -> Self {
        add.clone_into(&mut self.wear_add_prefix);
        replace.clone_into(&mut self.wear_replace_prefix);
        self
    }

    /// These settings with legacy naming on or off.
    #[must_use]
    pub const fn with_legacy_naming(mut self, enabled: bool) -> Self {
        self.legacy_naming = enabled;
        self
    }

    /// These settings with shared wear on or off.
    #[must_use]
    pub const fn with_shared_wear(mut self, enabled: bool) -> Self {
        self.shared_wear = enabled;
        self
    }
}

// --------------------------------------------------------------- the naming

/// The first parenthesised text of `text` and the byte offset of its `(`,
/// nesting respected (`rlvGetFirstParenthesisedText`, `rlvhelper.cpp:2032`).
///
/// `None` when there is no `(` or it is never closed.
fn first_parenthesised(text: &str) -> Option<(usize, &str)> {
    let start = text.find('(')?;
    let mut level = 1_u32;
    for (offset, ch) in text
        .char_indices()
        .skip_while(|&(offset, _)| offset <= start)
    {
        match ch {
            '(' => level = level.saturating_add(1),
            ')' => {
                level = level.saturating_sub(1);
                if level == 0 {
                    return Some((start, text.get(start.saturating_add(1)..offset)?));
                }
            }
            _ => {}
        }
    }
    None
}

/// The last parenthesised text of `text`, nesting respected
/// (`rlvGetLastParenthesisedText`, `rlvhelper.cpp:2060`).
fn last_parenthesised(text: &str) -> Option<&str> {
    let end = text.rfind(')')?;
    let mut level = 1_u32;
    for (offset, ch) in text
        .char_indices()
        .rev()
        .skip_while(|&(offset, _)| offset >= end)
    {
        match ch {
            ')' => level = level.saturating_add(1),
            '(' => {
                level = level.saturating_sub(1);
                if level == 0 {
                    return text.get(offset.saturating_add(1)..end);
                }
            }
            _ => {}
        }
    }
    None
}

/// The attachment point a **folder** name names
/// (`RlvAttachPtLookup::getAttachPointIndex(LLInventoryCategory*)`,
/// `rlvlocks.cpp:85`).
///
/// The modern form is `.(skull)` — a hidden folder whose name opens with the
/// point in parentheses. Legacy naming also reads `(skull)`, a bare `skull` or
/// `.skull`, and `Hat (skull)` (`getAttachPointIndexLegacy`, `rlvlocks.cpp:143`).
#[must_use]
pub fn attach_point_of_folder_name(name: &str, legacy: bool) -> Option<RlvAttachmentPoint> {
    if legacy {
        return attach_point_of_folder_name_legacy(name);
    }
    let (start, inner) = first_parenthesised(name)?;
    (start == 1 && name.starts_with(FOLDER_PREFIX_HIDDEN))
        .then(|| RlvAttachmentPoint::from_name(inner.trim()))
        .flatten()
}

/// The legacy reading of a folder name, kept to the letter of the reference's
/// conditions — including that it does not trim.
fn attach_point_of_folder_name_legacy(name: &str) -> Option<RlvAttachmentPoint> {
    if name.is_empty() {
        return None;
    }
    let candidate = match first_parenthesised(name) {
        Some((start, inner)) if !inner.is_empty() => {
            // "(point)" and ".(point)" keep the first block; anything with
            // other text around it is "Folder (point)", which reads the last.
            let leads = start == 0 || (start == 1 && name.starts_with(FOLDER_PREFIX_HIDDEN));
            let ends_there = start.saturating_add(inner.len()).saturating_add(1) == name.len();
            if leads || ends_there {
                inner
            } else {
                last_parenthesised(name).unwrap_or_default()
            }
        }
        _ => name.strip_prefix(FOLDER_PREFIX_HIDDEN).unwrap_or(name),
    };
    RlvAttachmentPoint::from_name(candidate)
}

/// Whether a folder of this name is **folded** into its parent
/// (`RlvInventory::isFoldedFolder`, `rlvinventory.h:307`): one that names an
/// attachment point, or `.(nostrip)`.
///
/// Without legacy naming only a hidden (`.`-prefixed) name can fold.
#[must_use]
pub fn is_folded_folder(name: &str, legacy: bool) -> bool {
    if name.is_empty() || !(legacy || name.starts_with(FOLDER_PREFIX_HIDDEN)) {
        return false;
    }
    attach_point_of_folder_name(name, legacy).is_some() || name == NOSTRIP_FOLDER_NAME
}

/// The one folded folder that names no point.
const NOSTRIP_FOLDER_NAME: &str = ".(nostrip)";

/// The attachment point an object item is to be worn on, by the naming
/// convention (`RlvAttachPtLookup::getAttachPointIndex(LLInventoryItem*)`,
/// `rlvlocks.cpp:103`).
///
/// A link first asks the item it links to, then its own folder (never its own
/// name). For a real item the name's last parenthesised text and the folder's
/// name both count; which is asked first depends on whether the item may be
/// modified — a no-modify item cannot be renamed by the user, so its folder is
/// the more deliberate statement.
#[must_use]
pub fn attach_point_of_item(
    item: &RlvInventoryItem,
    source: &(impl RlvInventorySource + ?Sized),
    legacy: bool,
) -> Option<RlvAttachmentPoint> {
    attach_point_of_item_following(item, source, legacy, true)
}

/// [`attach_point_of_item`], with link-following switched by `follow`.
fn attach_point_of_item_following(
    item: &RlvInventoryItem,
    source: &(impl RlvInventorySource + ?Sized),
    legacy: bool,
    follow: bool,
) -> Option<RlvAttachmentPoint> {
    if item.kind != RlvItemKind::Object {
        return None;
    }
    if follow
        && let Some(target) = item.link.and_then(|target| source.item(target))
        && let Some(point) = attach_point_of_item_following(&target, source, legacy, false)
    {
        return Some(point);
    }
    let from_name = || {
        if item.is_link() {
            return None;
        }
        last_parenthesised(&item.name)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .and_then(RlvAttachmentPoint::from_name)
    };
    let from_folder = || {
        source
            .folder_name(item.parent)
            .and_then(|name| attach_point_of_folder_name(&name, legacy))
    };
    if item.modifiable {
        from_name().or_else(from_folder)
    } else {
        from_folder().or_else(from_name)
    }
}

/// Whether `item` may be stripped by a command (`RlvForceWear::isStrippable`,
/// `rlvhelper.cpp:1546`).
///
/// `nostrip` anywhere in the item's name — a link's target's name, never the
/// link's own — or in the name of the folder it is in exempts it. The walk goes
/// further up only through *folded* folders, so `Outfit/.(nostrip)/Collar` is
/// exempt but `Nostrip things/Outfit/Collar` is not.
#[must_use]
pub fn is_item_strippable(
    item: &RlvInventoryItem,
    source: &(impl RlvInventorySource + ?Sized),
    legacy: bool,
) -> bool {
    if let Some(target) = item.link {
        if source
            .item(target)
            .is_some_and(|target| !is_item_strippable(&target, source, legacy))
        {
            return false;
        }
    } else if item.name.contains(NOSTRIP_FLAG) {
        return false;
    }
    let root = source.inventory_root();
    let mut folder = Some(item.parent);
    for _ in 0..MAX_FOLDER_DEPTH {
        let Some(current) = folder else { break };
        let Some(name) = source.folder_name(current) else {
            break;
        };
        if name.contains(NOSTRIP_FLAG) {
            return false;
        }
        let parent = source.folder_parent(current);
        folder = (parent != root && is_folded_folder(&name, legacy))
            .then_some(parent)
            .flatten();
    }
    true
}

// --------------------------------------------------------- the shared folder

/// What a force-wear does with the things it collects
/// (`RlvForceWear::EWearAction`, `rlvhelper.h:487`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RlvOutfitAction {
    /// Put it on, taking off what is in the way (`ACTION_WEAR_REPLACE`).
    Replace,
    /// Put it on alongside what is already there (`ACTION_WEAR_ADD`).
    Add,
    /// Take it off (`ACTION_REMOVE`).
    Remove,
}

impl RlvOutfitAction {
    /// Whether this puts things on (`RlvForceWear::isWearAction`).
    #[must_use]
    pub const fn is_wear(self) -> bool {
        matches!(self, Self::Replace | Self::Add)
    }

    /// The wear this is, for the watchdog, or `None` for a removal.
    #[must_use]
    pub const fn wear(self) -> Option<RlvWearAction> {
        match self {
            Self::Replace => Some(RlvWearAction::Replace),
            Self::Add => Some(RlvWearAction::Add),
            Self::Remove => None,
        }
    }
}

/// What the collector found under one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RlvCollected {
    /// The direct child folders that count as folders of their own — the rows
    /// `@getinvworn` reports.
    pub folders: Vec<Uuid>,
    /// Every item to wear or take off, links as they are, in walk order.
    pub items: Vec<RlvInventoryItem>,
    /// What to do with each item, by the folder it is in: a `+` folder under a
    /// replace says add, and so on. Read it with
    /// [`RlvCollected::action_for`].
    actions: BTreeMap<Uuid, RlvOutfitAction>,
    /// Folded folders, and folders reached through a folder link, mapped to the
    /// folder they count as part of.
    folding: BTreeMap<Uuid, Uuid>,
    /// The action the walk was asked for, after the folder's own prefix.
    action: RlvOutfitAction,
}

/// A shared-folder view over an inventory: the `#RLV` rules, asked on demand.
#[derive(Debug, Clone, Copy)]
pub struct RlvSharedInventory<'source, S: ?Sized> {
    /// Where the facts come from.
    source: &'source S,
    /// How names are read.
    settings: &'source RlvSharedSettings,
}

impl<'source, S: RlvInventorySource + ?Sized> RlvSharedInventory<'source, S> {
    /// The shared folder rules over `source`.
    #[must_use]
    pub const fn new(source: &'source S, settings: &'source RlvSharedSettings) -> Self {
        Self { source, settings }
    }

    /// The facts this view reads.
    #[must_use]
    pub const fn source(&self) -> &'source S {
        self.source
    }

    /// The settings this view reads names by.
    #[must_use]
    pub const fn settings(&self) -> &'source RlvSharedSettings {
        self.settings
    }

    /// The `#RLV` folder (`RlvInventory::getSharedRootID`,
    /// `rlvinventory.cpp:240`).
    ///
    /// There may be several top-level folders of that name; the first with
    /// sub-folders wins, otherwise the last of them.
    #[must_use]
    pub fn shared_root(&self) -> Option<Uuid> {
        let root = self.source.inventory_root()?;
        let mut found = None;
        for folder in self.source.child_folders(root) {
            if self.source.folder_name(folder).as_deref() == Some(SHARED_ROOT_FOLDER) {
                found = Some(folder);
                if !self.source.child_folders(folder).is_empty() {
                    break;
                }
            }
        }
        found
    }

    /// The child of `parent` that `name` names (`getSharedFolder(idParent, …)`,
    /// `rlvinventory.cpp:267`): an exact case-insensitive match, else — when
    /// `partial` — the first non-hidden folder whose name contains it.
    pub(crate) fn child_named(&self, parent: Uuid, name: &str, partial: bool) -> Option<Uuid> {
        if name.is_empty() {
            return None;
        }
        let wanted = name.to_lowercase();
        let mut first_partial = None;
        for folder in self.source.child_folders(parent) {
            let Some(folder_name) = self.source.folder_name(folder) else {
                continue;
            };
            let lower = folder_name.to_lowercase();
            if lower == wanted {
                return Some(folder);
            }
            if partial
                && first_partial.is_none()
                && !folder_name.starts_with(FOLDER_PREFIX_HIDDEN)
                && lower.contains(&wanted)
            {
                first_partial = Some(folder);
            }
        }
        first_partial
    }

    /// The shared folder at `path`, relative to `#RLV`
    /// (`RlvInventory::getSharedFolder`, `rlvinventory.cpp:291`). Empty names
    /// in the path are skipped, so an empty path — or `///` — is `#RLV`
    /// itself.
    #[must_use]
    pub fn folder_at(&self, path: &str, partial: bool) -> Option<Uuid> {
        let mut folder = self.shared_root()?;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            folder = self.child_named(folder, name, partial)?;
        }
        Some(folder)
    }

    /// The `#RLV`-relative path of `folder` (`RlvInventory::getSharedPath`,
    /// `rlvinventory.cpp:311`): empty for `#RLV` itself, `None` for a folder
    /// that is not under it.
    #[must_use]
    pub fn path_of(&self, folder: Uuid) -> Option<String> {
        let shared = self.shared_root()?;
        let mut names = Vec::new();
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            if current == shared {
                names.reverse();
                return Some(names.join("/"));
            }
            names.push(self.source.folder_name(current)?);
            current = self.source.folder_parent(current)?;
        }
        None
    }

    /// Whether `folder` is `ancestor` or below it.
    pub(crate) fn is_within(&self, folder: Uuid, ancestor: Uuid) -> bool {
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            if current == ancestor {
                return true;
            }
            match self.source.folder_parent(current) {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// Whether `folder` is somewhere *below* `#RLV`
    /// (`RlvInventory::isSharedFolder`, `rlvinventory.h:326`).
    #[must_use]
    pub fn is_shared_folder(&self, folder: Uuid) -> bool {
        self.shared_root()
            .is_some_and(|shared| shared != folder && self.is_within(folder, shared))
    }

    /// Whether `name` names a folded folder under these settings.
    #[must_use]
    pub fn is_folded(&self, name: &str) -> bool {
        is_folded_folder(name, self.settings.legacy_naming)
    }

    /// The folder `folder` counts as for paths and locks: itself, or the
    /// nearest ancestor that is not folded (`RlvInventory::getFoldedParent`,
    /// `rlvinventory.h:292`).
    #[must_use]
    pub fn folded_parent(&self, folder: Uuid) -> Option<Uuid> {
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            let name = self.source.folder_name(current)?;
            if !self.is_folded(&name) {
                return Some(current);
            }
            current = self.source.folder_parent(current)?;
        }
        None
    }

    /// The names of the folders directly in the shared folder at `path`, for
    /// `@getinv` (`RlvHandler::onGetInv`, `rlvhandler.cpp:3811`), or `None` if
    /// there is no such folder. Folded folders are left out; the hidden and
    /// unlistable ones the query layer drops itself.
    #[must_use]
    pub fn listed_children(&self, path: &str) -> Option<Vec<String>> {
        let folder = self.folder_at(path, true)?;
        Some(
            self.source
                .child_folders(folder)
                .into_iter()
                .filter_map(|child| self.source.folder_name(child))
                .filter(|name| !self.is_folded(name))
                .collect(),
        )
    }

    /// Every shared folder `criteria` matches, as `#RLV`-relative paths, in
    /// walk order (`RlvInventory::findSharedFolders`, `rlvinventory.cpp:199`,
    /// and `RlvCriteriaCategoryCollector`, `rlvinventory.h:178`).
    ///
    /// The criteria are `&&`-separated words, all of which a folder's
    /// lower-cased name has to contain. Hidden folders, folders a "give to
    /// `#RLV`" made (`~`) and names with a `/` in them never match.
    #[must_use]
    pub fn find_folders(&self, criteria: &str) -> Vec<String> {
        let words: Vec<&str> = criteria
            .split("&&")
            .filter(|word| !word.is_empty())
            .collect();
        let Some(shared) = self.shared_root() else {
            return Vec::new();
        };
        if words.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        self.find_below(shared, &words, &mut found, 0);
        found
    }

    /// The pre-order walk behind [`find_folders`](Self::find_folders).
    fn find_below(&self, folder: Uuid, words: &[&str], found: &mut Vec<String>, depth: usize) {
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        for child in self.source.child_folders(folder) {
            if let Some(name) = self.source.folder_name(child) {
                let lower = name.to_lowercase();
                let matches = !lower.is_empty()
                    && !lower.starts_with(FOLDER_PREFIX_HIDDEN)
                    && !lower.starts_with(FOLDER_PREFIX_PUT_INV)
                    && !lower.contains(FOLDER_INVALID_CHAR)
                    && words.iter().all(|word| lower.contains(word));
                if matches && let Some(path) = self.path_of(child) {
                    found.push(path);
                }
            }
            self.find_below(child, words, found, depth.saturating_add(1));
        }
    }

    /// The `#RLV`-relative paths of the folders holding `items`, one per item
    /// that is under `#RLV`, in the order given — duplicates kept, as the
    /// reference keeps them (`RlvInventory::getPath`, `rlvinventory.cpp:215`).
    ///
    /// An item in a folded folder is reported by its folder's parent.
    #[must_use]
    pub fn paths_of_items(&self, items: &[Uuid]) -> Vec<String> {
        self.folders_of_items(items)
            .into_iter()
            .filter_map(|folder| self.path_of(folder))
            .collect()
    }

    /// The folders [`paths_of_items`](Self::paths_of_items) names, as ids —
    /// what a force-wear of "the folders this is worn from" and a folder lock
    /// on an attachment resolve to.
    #[must_use]
    pub fn folders_of_items(&self, items: &[Uuid]) -> Vec<Uuid> {
        let Some(shared) = self.shared_root() else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|&id| self.source.item(id))
            .filter(|item| self.is_within(item.parent, shared))
            .filter_map(|item| match self.source.folder_name(item.parent) {
                Some(name) if self.is_folded(&name) => self.source.folder_parent(item.parent),
                _ => Some(item.parent),
            })
            .collect()
    }

    /// How much of the shared folder at `path` is worn, for `@getinvworn`
    /// (`RlvHandler::onGetInvWorn`, `rlvhandler.cpp:3848`), or `None` if there
    /// is no such folder.
    ///
    /// The items counted are exactly what `@attachall` would put on. Each
    /// counts toward the folder it is in (or, from a folded folder or a folder
    /// link, the folder it counts as part of) if that folder is the one asked
    /// about or one of its direct children, and toward the nearest of those
    /// above it otherwise. The children come out in **id order**, because the
    /// reference keeps them in a map keyed by id and reports them by walking
    /// it.
    #[must_use]
    pub fn wear_info(&self, path: &str) -> Option<RlvFolderWear> {
        let folder = self.folder_at(path, true)?;
        let collected = self.collect(folder, RlvOutfitAction::Replace, true);

        let mut counts: BTreeMap<Uuid, RlvFolderWearCounts> = BTreeMap::new();
        counts.insert(folder, RlvFolderWearCounts::default());
        for &child in &collected.folders {
            counts.insert(child, RlvFolderWearCounts::default());
        }

        for item in &collected.items {
            if !item.kind.is_wearable() {
                continue;
            }
            let parent = collected.folded_parent(item.parent);
            let Some(owner) = self.nearest_counted(parent, &counts) else {
                continue;
            };
            let worn = self.source.is_worn(item.target());
            if let Some(entry) = counts.get_mut(&owner) {
                let (worn_count, total) = if owner == parent {
                    (&mut entry.worn, &mut entry.total)
                } else {
                    (&mut entry.child_worn, &mut entry.child_total)
                };
                if worn {
                    *worn_count = worn_count.saturating_add(1);
                }
                *total = total.saturating_add(1);
            }
        }

        let own = counts.remove(&folder).unwrap_or_default();
        let children = counts
            .into_iter()
            .map(|(child, counts)| {
                RlvFolderWearChild::new(self.source.folder_name(child).unwrap_or_default(), counts)
            })
            .collect();
        Some(RlvFolderWear {
            worn: own.worn,
            total: own.total,
            children,
        })
    }

    /// The first of `folder` and its ancestors that has a row in `counts`.
    fn nearest_counted(
        &self,
        folder: Uuid,
        counts: &BTreeMap<Uuid, RlvFolderWearCounts>,
    ) -> Option<Uuid> {
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            if counts.contains_key(&current) {
                return Some(current);
            }
            current = self.source.folder_parent(current)?;
        }
        None
    }

    /// Collect what a force-wear of `folder` is about
    /// (`RlvWearableItemCollector` driven by `collectDescendentsIf` with folder
    /// links followed, `rlvinventory.cpp:687`).
    ///
    /// `subtree` is the `all` spelling: without it only the folder itself and
    /// its folded children are read; with it every non-hidden folder below as
    /// well. A folder link in a collected folder brings in the linked folder's
    /// own contents (and its folded children), never deeper.
    #[must_use]
    pub fn collect(&self, folder: Uuid, action: RlvOutfitAction, subtree: bool) -> RlvCollected {
        let mut walk = Collector::new(self, folder, action, subtree);
        walk.walk(folder, true, 0);
        walk.finish()
    }
}

impl RlvCollected {
    /// What to do with an item that is in `folder`
    /// (`RlvWearableItemCollector::getWearAction`, `rlvinventory.cpp:734`).
    ///
    /// The nearest collected folder at or above `folder` decides; a removal is
    /// always a removal.
    #[must_use]
    pub fn action_for(
        &self,
        folder: Uuid,
        source: &(impl RlvInventorySource + ?Sized),
    ) -> RlvOutfitAction {
        if !self.action.is_wear() {
            return self.action;
        }
        let root = source.inventory_root();
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            if let Some(&action) = self.actions.get(&current) {
                return action;
            }
            match source.folder_parent(current) {
                Some(parent) if Some(parent) != root => current = parent,
                _ => break,
            }
        }
        self.action
    }

    /// The folder an item in `folder` counts as being in: `folder` itself,
    /// unless it was folded into (or linked under) another
    /// (`RlvWearableItemCollector::getFoldedParent`, `rlvinventory.cpp:722`).
    #[must_use]
    pub fn folded_parent(&self, folder: Uuid) -> Uuid {
        let mut current = folder;
        for _ in 0..MAX_FOLDER_DEPTH {
            match self.folding.get(&current) {
                Some(&parent) => current = parent,
                None => break,
            }
        }
        current
    }
}

/// The state of one collection walk — the fields of the reference's
/// `RlvWearableItemCollector`.
struct Collector<'walk, 'source, S: ?Sized> {
    /// The shared view being walked.
    shared: &'walk RlvSharedInventory<'source, S>,
    /// The folder the walk started at.
    root: Uuid,
    /// The walk's action, after the root folder's own prefix.
    action: RlvOutfitAction,
    /// Whether every non-hidden folder below counts (`FLAG_MATCHALL`).
    match_all: bool,
    /// The add prefix, unless it is unusable (a hidden-looking one).
    add_prefix: &'walk str,
    /// The replace prefix, unless it is unusable.
    replace_prefix: &'walk str,
    /// Folders whose contents are collected (`m_Wearable`).
    wearable: Vec<Uuid>,
    /// Folded folders (`m_Folded`).
    folded: Vec<Uuid>,
    /// Folders reached through a folder link (`m_Linked`).
    linked: Vec<Uuid>,
    /// What the result will carry.
    out: RlvCollected,
}

impl<'walk, 'source, S: RlvInventorySource + ?Sized> Collector<'walk, 'source, S> {
    /// Start a walk at `root` (`RlvWearableItemCollector` constructor,
    /// `rlvinventory.cpp:687`).
    fn new(
        shared: &'walk RlvSharedInventory<'source, S>,
        root: Uuid,
        action: RlvOutfitAction,
        match_all: bool,
    ) -> Self {
        // A prefix that starts with `.` would make every folder it marks
        // hidden, so the reference refuses it (the lone `.` excepted).
        let usable = |prefix: &'walk str| {
            if prefix.len() > 1 && prefix.starts_with(FOLDER_PREFIX_HIDDEN) {
                ""
            } else {
                prefix
            }
        };
        let mut collector = Self {
            shared,
            root,
            action,
            match_all,
            add_prefix: usable(&shared.settings.wear_add_prefix),
            replace_prefix: usable(&shared.settings.wear_replace_prefix),
            wearable: vec![root],
            folded: Vec::new(),
            linked: Vec::new(),
            out: RlvCollected {
                folders: Vec::new(),
                items: Vec::new(),
                actions: BTreeMap::new(),
                folding: BTreeMap::new(),
                action,
            },
        };
        // A prefix on the folder that was asked for overrides the command.
        collector.action = collector.normal_action(root);
        collector.out.action = collector.action;
        collector.out.actions.insert(root, collector.action);
        collector
    }

    /// The action a folder's own name asks for
    /// (`getWearActionNormal`, `rlvinventory.cpp:705`).
    fn normal_action(&self, folder: Uuid) -> RlvOutfitAction {
        let name = self.shared.source.folder_name(folder).unwrap_or_default();
        if self.action == RlvOutfitAction::Replace
            && !self.add_prefix.is_empty()
            && name.starts_with(self.add_prefix)
        {
            return RlvOutfitAction::Add;
        }
        if self.action == RlvOutfitAction::Add
            && !self.replace_prefix.is_empty()
            && name.starts_with(self.replace_prefix)
        {
            return RlvOutfitAction::Replace;
        }
        if folder == self.root {
            return self.action;
        }
        self.shared
            .source
            .folder_parent(folder)
            .map_or(self.action, |parent| {
                self.out.action_for(parent, self.shared.source)
            })
    }

    /// Visit `folder`'s children (`LLInventoryModel::collectDescendentsIf`,
    /// `llinventorymodel.cpp:1337`): sub-folders first, each followed by its
    /// own walk, then the items, then — when `follow_links` — the folders the
    /// items link to, one level deep.
    fn walk(&mut self, folder: Uuid, follow_links: bool, depth: usize) {
        if depth >= MAX_FOLDER_DEPTH {
            return;
        }
        let source = self.shared.source;
        for child in source.child_folders(folder) {
            if self.on_folder(child) {
                self.out.folders.push(child);
            }
            self.walk(child, follow_links, depth.saturating_add(1));
        }
        let items = source.folder_items(folder);
        for item in &items {
            if self.on_item(item) {
                self.out.items.push(item.clone());
            }
        }
        if follow_links {
            for item in &items {
                if item.kind != RlvItemKind::FolderLink {
                    continue;
                }
                let Some(linked) = item.link else { continue };
                if source.folder_name(linked).is_none() || source.is_outfit_folder(linked) {
                    continue;
                }
                if self.on_folder(linked) {
                    self.out.folders.push(linked);
                }
                self.walk(linked, false, depth.saturating_add(1));
            }
        }
    }

    /// Decide about one folder (`onCollectFolder`, `rlvinventory.cpp:748`).
    /// `true` only for a direct child of the walk's root that is collected —
    /// the rows `@getinvworn` reports.
    fn on_folder(&mut self, folder: Uuid) -> bool {
        let source = self.shared.source;
        let linked = self.linked.contains(&folder);
        let parent = source.folder_parent(folder);
        if !linked && !parent.is_some_and(|parent| self.wearable.contains(&parent)) {
            return false;
        }
        let Some(name) = source.folder_name(folder) else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        let attach = self.action.is_wear();
        let match_all = !linked && self.match_all;

        if !linked && self.shared.is_folded(&name) {
            // Attaching from a folded folder takes its one attachment; with
            // more than one in it the folder means nothing.
            if !attach || self.direct_object_count(folder) == 1 {
                self.folded.insert(0, folder);
                if let Some(parent) = parent {
                    self.out.folding.insert(folder, parent);
                }
            }
        } else if !name.starts_with(FOLDER_PREFIX_HIDDEN)
            && (match_all || linked)
            && !parent.is_some_and(|parent| self.linked.contains(&parent))
        {
            self.wearable.insert(0, folder);
            let action = self.normal_action(folder);
            self.out.actions.insert(folder, action);
            return !linked && parent == Some(self.root);
        }
        false
    }

    /// How many objects are directly in `folder`
    /// (`getDirectDescendentsItemCount(…, AT_OBJECT)`, `rlvinventory.cpp:350`).
    fn direct_object_count(&self, folder: Uuid) -> usize {
        self.shared
            .source
            .folder_items(folder)
            .iter()
            .filter(|item| item.kind == RlvItemKind::Object)
            .count()
    }

    /// Decide about one item (`onCollectItem`, `rlvinventory.cpp:802`).
    fn on_item(&mut self, item: &RlvInventoryItem) -> bool {
        let source = self.shared.source;
        let legacy = self.shared.settings.legacy_naming;
        let attach = self.action.is_wear();
        if !attach && !is_item_strippable(item, source, legacy) {
            return false;
        }
        let parent = item.parent;
        let in_wearable = self.wearable.contains(&parent);
        let in_folded = self.folded.contains(&parent);
        match item.kind {
            RlvItemKind::BodyPart | RlvItemKind::Clothing => {
                // Body parts never come off.
                if item.kind == RlvItemKind::BodyPart && !attach {
                    return false;
                }
                in_wearable || (attach && in_folded && is_item_strippable(item, source, legacy))
            }
            RlvItemKind::Object => {
                (in_wearable || in_folded)
                    && (!attach
                        || attach_point_of_item(item, source, legacy).is_some()
                        || self.shared.settings.shared_wear)
            }
            RlvItemKind::Gesture => in_wearable,
            RlvItemKind::FolderLink => {
                if let Some(linked) = item.link
                    && source.folder_name(linked).is_some()
                    && !source.is_outfit_folder(linked)
                    && self.shared.is_within(parent, self.root)
                    && !self.shared.is_within(linked, self.root)
                {
                    // The linked folder's contents count as the link's
                    // folder's own.
                    self.out.folding.insert(linked, parent);
                    self.linked.insert(0, linked);
                }
                false
            }
            RlvItemKind::Other => false,
        }
    }

    /// The finished collection.
    fn finish(self) -> RlvCollected {
        self.out
    }
}

#[cfg(test)]
mod tests;
