//! Reading the sets out of the inventory: the reference's `AOEngine::update`,
//! `reloadStateAnimations`, `readAnimationLinks` and `findForeignItems`.
//!
//! The reading is a pure function of an [`InventoryView`], so it can be run
//! again whenever the `#AO` folder changes and tested without a grid. What it
//! finds wrong it reports rather than fixes: the folders still to fetch, the
//! items that are not animation links (moved to Lost And Found by the
//! runtime) and the places that do not match the list (rewritten by the
//! runtime, as `updateSortOrder` does).

use std::collections::HashMap;

use sl_client_bevy::{InventoryFolderKey, InventoryKey, Uuid};

use crate::folders::{
    group_sort_order, is_track_folder, parse_cycle_options, parse_set_folder, sort_order_of, tokens,
};
use crate::set::{Animation, AoSet, AoState, Step, Track};

/// A folder as the reading sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewFolder {
    /// Its id.
    pub id: InventoryFolderKey,
    /// Its name.
    pub name: String,
}

/// An item as the reading sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewItem {
    /// Its id.
    pub id: InventoryKey,
    /// Its name.
    pub name: String,
    /// Its description: a link's place in its list.
    pub description: String,
    /// Whether it is a link to an item.
    pub is_link: bool,
    /// The item a link links to.
    pub linked: InventoryKey,
    /// Whether the item is (a link to) an animation, by its inventory type,
    /// which a link mirrors from its target; `None` where that is unknown.
    pub is_animation: Option<bool>,
    /// The animation's asset, `None` while a link's target is not loaded.
    pub asset_id: Option<Uuid>,
}

/// What the reading reads of the inventory.
pub trait InventoryView {
    /// A folder's subfolders.
    fn folders(&self, folder: InventoryFolderKey) -> Vec<ViewFolder>;
    /// A folder's items.
    fn items(&self, folder: InventoryFolderKey) -> Vec<ViewItem>;
    /// Whether a folder's contents are known (`isCategoryComplete`).
    fn is_loaded(&self, folder: InventoryFolderKey) -> bool;
}

/// A place to write back: a link's description or a group folder's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortFix {
    /// Set a link's description to its place.
    Item {
        /// The link.
        item: InventoryKey,
        /// Its place.
        order: i32,
    },
    /// Rename a group folder for its place.
    Group {
        /// The group's folder.
        folder: InventoryFolderKey,
        /// Its name.
        name: String,
        /// Its place.
        order: i32,
    },
}

/// What reading the `#AO` folder came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeRead {
    /// The sets, in folder order, each `complete` when every folder of it
    /// was read.
    pub sets: Vec<AoSet>,
    /// The default set's name (the last `:**` read).
    pub default: Option<String>,
    /// The folders whose contents are still to be fetched.
    pub to_fetch: Vec<InventoryFolderKey>,
    /// The items that are not animation links.
    pub foreign: Vec<InventoryKey>,
    /// The places to write back.
    pub sort_fixes: Vec<SortFix>,
    /// The items links point to that are not loaded, to fetch.
    pub unresolved: Vec<InventoryKey>,
}

impl TreeRead {
    /// Whether every set was read in full.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.to_fetch.is_empty()
    }
}

/// Read the sets in `ao_folder`; `names` overrides folder names the runtime
/// renamed and the inventory does not show yet.
#[must_use]
pub fn read_tree(
    view: &impl InventoryView,
    ao_folder: InventoryFolderKey,
    names: &HashMap<InventoryFolderKey, String>,
) -> TreeRead {
    let mut read = TreeRead::default();
    if !view.is_loaded(ao_folder) {
        read.to_fetch.push(ao_folder);
        return read;
    }
    let name_of = |folder: &ViewFolder| {
        names
            .get(&folder.id)
            .cloned()
            .unwrap_or_else(|| folder.name.clone())
    };
    foreign_items(view, ao_folder, &mut read.foreign);
    for set_folder in view.folders(ao_folder) {
        let Some(parsed) = parse_set_folder(&name_of(&set_folder)) else {
            continue;
        };
        let mut set = AoSet::new(set_folder.id.uuid(), &parsed.name);
        set.sit_override = parsed.sit_override;
        set.smart = parsed.smart;
        set.mouselook_stand_disable = parsed.mouselook_stand_disable;
        if parsed.default {
            read.default = Some(parsed.name.clone());
        }
        set.complete = view.is_loaded(set_folder.id);
        if !set.complete {
            read.to_fetch.push(set_folder.id);
            read.sets.push(set);
            continue;
        }
        for state_folder in view.folders(set_folder.id) {
            let name = name_of(&state_folder);
            let parts = tokens(&name);
            let Some((state_name, options)) = parts.split_first() else {
                continue;
            };
            let Some(state) = AoState::by_name(state_name) else {
                continue;
            };
            let (cycle, _unknown) = parse_cycle_options(options);
            let complete = read_state(view, &mut set, state, &state_folder, &name_of, &mut read);
            if let Some(data) = set.state_mut(state) {
                data.folder_id = Some(state_folder.id.uuid());
                data.cycle = cycle.cycle;
                data.random = cycle.random;
                data.cycle_time = cycle.cycle_time;
            }
            set.complete &= complete;
        }
        read.sets.push(set);
    }
    read
}

/// Read one state folder's links, groups and tracks into `set`; `false` when
/// a folder of it is still to be fetched.
fn read_state(
    view: &impl InventoryView,
    set: &mut AoSet,
    state: AoState,
    folder: &ViewFolder,
    name_of: &impl Fn(&ViewFolder) -> String,
    read: &mut TreeRead,
) -> bool {
    let Some(data) = set.state_mut(state) else {
        return true;
    };
    if !view.is_loaded(folder.id) {
        read.to_fetch.push(folder.id);
        return false;
    }
    let mut complete = true;
    let mut steps: Vec<Step> = Vec::new();
    for animation in read_links(view, folder.id, read) {
        insert_step(&mut steps, Step::single(animation));
    }
    for sub in view.folders(folder.id) {
        let name = name_of(&sub);
        let parts = tokens(&name);
        let Some((sub_name, options)) = parts.split_first() else {
            continue;
        };
        if !view.is_loaded(sub.id) {
            read.to_fetch.push(sub.id);
            complete = false;
            continue;
        }
        let mut animations = read_links(view, sub.id, read);
        fix_member_orders(&mut animations, read);
        if is_track_folder(options) {
            let (cycle, _unknown) = parse_cycle_options(options);
            let mut track = Track::new(sub_name, sub.id.uuid());
            track.cycle = cycle.cycle;
            track.random = cycle.random;
            track.cycle_time = cycle.cycle_time;
            track.animations = animations;
            data.tracks.push(track);
        } else if !animations.is_empty() {
            let (order, _unknown) = group_sort_order(options);
            insert_step(
                &mut steps,
                Step {
                    name: (*sub_name).to_owned(),
                    inventory_id: sub.id.uuid(),
                    sort_order: order,
                    is_group: true,
                    members: animations,
                },
            );
        }
    }
    for (index, step) in steps.iter_mut().enumerate() {
        let order = i32::try_from(index).unwrap_or(i32::MAX);
        if step.sort_order == order {
            continue;
        }
        step.sort_order = order;
        read.sort_fixes.push(if step.is_group {
            SortFix::Group {
                folder: InventoryFolderKey::from(step.inventory_id),
                name: step.name.clone(),
                order,
            }
        } else {
            SortFix::Item {
                item: InventoryKey::from(step.inventory_id),
                order,
            }
        });
    }
    data.steps = steps;
    complete
}

/// Put `step` before the first step placed after it, or at the end when its
/// place is unknown (`insertStep`).
fn insert_step(steps: &mut Vec<Step>, step: Step) {
    let at = (step.sort_order != -1)
        .then(|| {
            steps
                .iter()
                .position(|other| other.sort_order > step.sort_order)
        })
        .flatten()
        .unwrap_or(steps.len());
    steps.insert(at, step);
}

/// A folder's animation links in their order (`readAnimationLinks`): a link
/// of unknown place goes last.
fn read_links(
    view: &impl InventoryView,
    folder: InventoryFolderKey,
    read: &mut TreeRead,
) -> Vec<Animation> {
    let mut animations: Vec<Animation> = Vec::new();
    for item in view.items(folder) {
        if !item.is_link || item.is_animation == Some(false) {
            continue;
        }
        if item.asset_id.is_none() {
            read.unresolved.push(item.linked);
        }
        let animation = Animation {
            name: item.name.clone(),
            asset_id: item.asset_id,
            item_id: item.id,
            original_id: item.linked,
            sort_order: sort_order_of(&item.description),
        };
        let at = (animation.sort_order != -1)
            .then(|| {
                animations
                    .iter()
                    .position(|other| other.sort_order > animation.sort_order)
            })
            .flatten()
            .unwrap_or(animations.len());
        animations.insert(at, animation);
    }
    animations
}

/// Number a group's or track's members by their place
/// (`updateMemberSortOrder`).
fn fix_member_orders(animations: &mut [Animation], read: &mut TreeRead) {
    for (index, animation) in animations.iter_mut().enumerate() {
        let order = i32::try_from(index).unwrap_or(i32::MAX);
        if animation.sort_order != order {
            animation.sort_order = order;
            read.sort_fixes.push(SortFix::Item {
                item: animation.item_id,
                order,
            });
        }
    }
}

/// Every item under `folder` that is not a link to an animation
/// (`findForeignItems`); a link whose target is unknown yet is left alone.
pub fn foreign_items(
    view: &impl InventoryView,
    folder: InventoryFolderKey,
    out: &mut Vec<InventoryKey>,
) {
    for sub in view.folders(folder) {
        foreign_items(view, sub.id, out);
    }
    for item in view.items(folder) {
        if !item.is_link || item.is_animation == Some(false) {
            out.push(item.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// A fake inventory.
    #[derive(Default)]
    struct Fake {
        /// Folders by parent.
        folders: HashMap<InventoryFolderKey, Vec<ViewFolder>>,
        /// Items by folder.
        items: HashMap<InventoryFolderKey, Vec<ViewItem>>,
        /// Folders not loaded.
        unloaded: Vec<InventoryFolderKey>,
    }

    impl InventoryView for Fake {
        fn folders(&self, folder: InventoryFolderKey) -> Vec<ViewFolder> {
            self.folders.get(&folder).cloned().unwrap_or_default()
        }
        fn items(&self, folder: InventoryFolderKey) -> Vec<ViewItem> {
            self.items.get(&folder).cloned().unwrap_or_default()
        }
        fn is_loaded(&self, folder: InventoryFolderKey) -> bool {
            !self.unloaded.contains(&folder)
        }
    }

    /// Folder key `n`.
    fn folder(number: u128) -> InventoryFolderKey {
        InventoryFolderKey::from(Uuid::from_u128(number))
    }

    impl Fake {
        /// Add folder `id` named `name` under `parent`.
        fn folder(&mut self, parent: u128, id: u128, name: &str) {
            self.folders
                .entry(folder(parent))
                .or_default()
                .push(ViewFolder {
                    id: folder(id),
                    name: name.to_owned(),
                });
        }

        /// Add an animation link `id` with `description` under `parent`.
        fn link(&mut self, parent: u128, id: u128, description: &str) {
            self.items
                .entry(folder(parent))
                .or_default()
                .push(ViewItem {
                    id: InventoryKey::from(Uuid::from_u128(id)),
                    name: format!("anim {id}"),
                    description: description.to_owned(),
                    is_link: true,
                    linked: InventoryKey::from(Uuid::from_u128(id.saturating_add(1000))),
                    is_animation: Some(true),
                    asset_id: Some(Uuid::from_u128(id.saturating_add(2000))),
                });
        }
    }

    /// The names of a state's steps.
    fn step_names(set: &AoSet, state: AoState) -> Vec<String> {
        set.state(state)
            .map(|data| data.steps.iter().map(|step| step.name.clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn sets_states_groups_and_tracks_are_read() {
        let mut fake = Fake::default();
        fake.folder(1, 10, "Main:SO:**");
        fake.folder(10, 20, "Walking:CT12.50:CY");
        fake.link(20, 100, "1");
        fake.link(20, 101, "0");
        fake.folder(20, 30, "Group 1:OR2");
        fake.link(30, 102, "0");
        fake.link(30, 103, "1");
        fake.folder(20, 31, "Track 1:TR:RN");
        fake.link(31, 104, "0");
        let read = read_tree(&fake, folder(1), &HashMap::new());
        assert!(read.is_complete());
        assert_eq!(read.default, Some("Main".to_owned()));
        assert_eq!(read.sort_fixes, Vec::new());
        let set = read
            .sets
            .first()
            .cloned()
            .unwrap_or_else(|| AoSet::new(Uuid::nil(), ""));
        assert!(set.sit_override);
        assert!(set.complete);
        assert_eq!(
            step_names(&set, AoState::Walking),
            vec![
                "anim 101".to_owned(),
                "anim 100".to_owned(),
                "Group 1".to_owned()
            ]
        );
        let walking = set
            .state(AoState::Walking)
            .cloned()
            .unwrap_or_else(|| crate::set::StateData::new(AoState::Walking));
        assert!(walking.cycle);
        assert!((walking.cycle_time - 12.5).abs() < f32::EPSILON);
        assert_eq!(walking.tracks.len(), 1);
        assert_eq!(walking.tracks.first().map(|track| track.random), Some(true));
    }

    #[test]
    fn places_out_of_line_are_renumbered() {
        let mut fake = Fake::default();
        fake.folder(1, 10, "Set");
        fake.folder(10, 20, "Standing");
        fake.link(20, 100, "5");
        fake.link(20, 101, "");
        fake.folder(20, 30, "Group 1:OR9");
        fake.link(30, 102, "3");
        let read = read_tree(&fake, folder(1), &HashMap::new());
        assert_eq!(
            read.sort_fixes,
            vec![
                SortFix::Item {
                    item: InventoryKey::from(Uuid::from_u128(102)),
                    order: 0
                },
                SortFix::Item {
                    item: InventoryKey::from(Uuid::from_u128(100)),
                    order: 0
                },
                SortFix::Item {
                    item: InventoryKey::from(Uuid::from_u128(101)),
                    order: 1
                },
                SortFix::Group {
                    folder: folder(30),
                    name: "Group 1".to_owned(),
                    order: 2
                },
            ]
        );
    }

    #[test]
    fn unloaded_folders_are_asked_for_and_foreign_items_named() {
        let mut fake = Fake::default();
        fake.folder(1, 10, "Set");
        fake.folder(10, 20, "Standing");
        fake.unloaded.push(folder(20));
        fake.items.entry(folder(10)).or_default().push(ViewItem {
            id: InventoryKey::from(Uuid::from_u128(500)),
            name: "a notecard".to_owned(),
            description: String::new(),
            is_link: false,
            linked: InventoryKey::from(Uuid::nil()),
            is_animation: Some(false),
            asset_id: None,
        });
        let read = read_tree(&fake, folder(1), &HashMap::new());
        assert_eq!(read.to_fetch, vec![folder(20)]);
        assert_eq!(read.foreign, vec![InventoryKey::from(Uuid::from_u128(500))]);
        assert!(!read.sets.first().is_some_and(|set| set.complete));
    }

    #[test]
    fn a_pending_rename_wins_over_the_folder_name() {
        let mut fake = Fake::default();
        fake.folder(1, 10, "Set");
        let mut names = HashMap::new();
        names.insert(folder(10), "Set:SM:DM".to_owned());
        let read = read_tree(&fake, folder(1), &names);
        let set = read
            .sets
            .first()
            .cloned()
            .unwrap_or_else(|| AoSet::new(Uuid::nil(), ""));
        assert!(set.smart);
        assert!(set.mouselook_stand_disable);
    }
}
