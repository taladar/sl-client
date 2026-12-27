//! Editing the sets: the inventory changes each edit of the AO window comes
//! to (the reference's `addSet`, `addAnimations`, `removeAnimations`,
//! `swapWithPrevious` / `swapWithNext`, `createGroup`, `moveOutOfGroup`,
//! `addTrack`, `renameSet` and the rest).
//!
//! A set lives in the inventory (see [`crate::folders`]), and the runtime
//! reads it back from there whenever the `#AO` folder changes, so an edit is
//! nothing but the folder, link and description changes it makes; the engine
//! sees the result in the next read. Each planner here is a pure function of
//! the set as it is now.

use sl_client_bevy::{InventoryFolderKey, InventoryKey};

use crate::folders::{
    group_folder_name, next_group_name, next_track_name, set_folder_name, state_folder_name,
    track_folder_name,
};
use crate::ops::AoOp;
use crate::set::{Animation, AoSet, StateData, Step, Track};

/// An animation item to add: the item linked to and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAnimation {
    /// The animation item (a link's target, resolved).
    pub item: InventoryKey,
    /// Its name.
    pub name: String,
}

impl From<&Animation> for NewAnimation {
    fn from(animation: &Animation) -> Self {
        Self {
            item: animation.original_id,
            name: animation.name.clone(),
        }
    }
}

/// A place as a link's description.
fn place(order: usize) -> String {
    order.to_string()
}

/// A place as a folder name's number.
fn order_of(order: usize) -> i32 {
    i32::try_from(order).unwrap_or(i32::MAX)
}

/// The key of a set's folder.
fn set_folder(set: &AoSet) -> InventoryFolderKey {
    InventoryFolderKey::from(set.folder_id)
}

/// The links of `animations` into `folder`, numbered from `first`.
fn links(folder: InventoryFolderKey, animations: &[NewAnimation], first: usize) -> Vec<AoOp> {
    animations
        .iter()
        .enumerate()
        .map(|(index, animation)| AoOp::Link {
            folder,
            target: animation.item,
            name: animation.name.clone(),
            description: place(first.saturating_add(index)),
        })
        .collect()
}

/// The state's folder, made first when it has none yet; the ops making it go
/// into `ops`.
fn state_folder(
    set: &AoSet,
    state: &StateData,
    mint: &mut impl FnMut() -> InventoryFolderKey,
    ops: &mut Vec<AoOp>,
) -> InventoryFolderKey {
    if let Some(folder) = state.folder_id {
        return InventoryFolderKey::from(folder);
    }
    let folder = mint();
    ops.push(AoOp::CreateFolder {
        folder,
        parent: set_folder(set),
        name: state_folder_name(state),
    });
    folder
}

/// A new set (`addSet`): an empty one, or a copy of `clone` with every state,
/// group and track (`Clone current set…`).
pub fn new_set(
    ao_folder: InventoryFolderKey,
    name: &str,
    clone: Option<&AoSet>,
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let folder = mint();
    let mut ops = vec![AoOp::CreateFolder {
        folder,
        parent: ao_folder,
        name: clone.map_or_else(
            || name.to_owned(),
            |source| {
                let mut copy = source.clone();
                name.clone_into(&mut copy.name);
                set_folder_name(&copy, false)
            },
        ),
    }];
    let Some(source) = clone else {
        return ops;
    };
    for state in source.states.iter().filter(|state| !state.is_empty()) {
        let state_key = mint();
        ops.push(AoOp::CreateFolder {
            folder: state_key,
            parent: folder,
            name: state_folder_name(state),
        });
        ops.extend(copy_state(state, state_key, mint));
    }
    ops
}

/// The contents of `state` linked anew into `folder`.
fn copy_state(
    state: &StateData,
    folder: InventoryFolderKey,
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let mut ops = Vec::new();
    for (index, step) in state.steps.iter().enumerate() {
        let members: Vec<NewAnimation> = step.members.iter().map(NewAnimation::from).collect();
        if step.is_group {
            let group = mint();
            ops.push(AoOp::CreateFolder {
                folder: group,
                parent: folder,
                name: group_folder_name(&step.name, order_of(index)),
            });
            ops.extend(links(group, &members, 0));
        } else {
            ops.extend(members.iter().map(|member| AoOp::Link {
                folder,
                target: member.item,
                name: member.name.clone(),
                description: place(index),
            }));
        }
    }
    for track in &state.tracks {
        let key = mint();
        ops.push(AoOp::CreateFolder {
            folder: key,
            parent: folder,
            name: track_folder_name(track),
        });
        let members: Vec<NewAnimation> = track.animations.iter().map(NewAnimation::from).collect();
        ops.extend(links(key, &members, 0));
    }
    ops
}

/// A set imported from a notecard: its folder, its states' folders and the
/// links and groups the notecard named.
pub fn import_set(
    ao_folder: InventoryFolderKey,
    set: &AoSet,
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    new_set(ao_folder, &set.name, Some(set), mint)
}

/// Remove a set (`removeSet`): its folder and everything in it.
#[must_use]
pub fn remove_set(set: &AoSet) -> Vec<AoOp> {
    vec![AoOp::PurgeFolder(set_folder(set))]
}

/// The renames that make every folder of `sets` carry its options as they
/// are now (`saveSet`, `saveState`, `saveTrack`); `name_of` is a folder's
/// name in the inventory now, and only the folders whose name differs are
/// renamed.
pub fn folder_renames(
    sets: &[AoSet],
    default: Option<usize>,
    name_of: impl Fn(InventoryFolderKey) -> Option<String>,
) -> Vec<AoOp> {
    let mut ops = Vec::new();
    let mut rename = |folder: InventoryFolderKey, wanted: String| {
        if name_of(folder).is_some_and(|name| name != wanted) {
            ops.push(AoOp::RenameFolder {
                folder,
                name: wanted,
            });
        }
    };
    for (index, set) in sets.iter().enumerate() {
        rename(
            set_folder(set),
            set_folder_name(set, default == Some(index)),
        );
        for state in &set.states {
            if let Some(folder) = state.folder_id {
                rename(InventoryFolderKey::from(folder), state_folder_name(state));
            }
            for track in &state.tracks {
                rename(
                    InventoryFolderKey::from(track.folder_id),
                    track_folder_name(track),
                );
            }
        }
    }
    ops
}

/// Add animations at the end of a state's list (`addAnimations`), making
/// the state's folder first if it has none.
pub fn add_animations(
    set: &AoSet,
    state: &StateData,
    animations: &[NewAnimation],
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let mut ops = Vec::new();
    let folder = state_folder(set, state, mint, &mut ops);
    ops.extend(links(folder, animations, state.steps.len()));
    ops
}

/// Add animations to a group (a drop on a group row).
#[must_use]
pub fn add_to_group(step: &Step, animations: &[NewAnimation]) -> Vec<AoOp> {
    if !step.is_group {
        return Vec::new();
    }
    links(
        InventoryFolderKey::from(step.inventory_id),
        animations,
        step.members.len(),
    )
}

/// Merge animations onto a single step, making a group of them in its place
/// (`createGroup` from a drop on a single row).
pub fn merge_into_group(
    state: &StateData,
    step_index: usize,
    animations: &[NewAnimation],
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let (Some(folder), Some(step)) = (state.folder_id, state.steps.get(step_index)) else {
        return Vec::new();
    };
    if step.is_group {
        return add_to_group(step, animations);
    }
    let group = mint();
    let mut members: Vec<NewAnimation> = step.members.iter().map(NewAnimation::from).collect();
    members.extend_from_slice(animations);
    let mut ops = vec![AoOp::CreateFolder {
        folder: group,
        parent: InventoryFolderKey::from(folder),
        name: group_folder_name(&next_group_name(state), order_of(step_index)),
    }];
    ops.extend(links(group, &members, 0));
    ops.push(AoOp::RemoveItems(
        step.members.iter().map(|member| member.item_id).collect(),
    ));
    ops
}

/// A new group made of a folder's animations, at the end of the list (a
/// folder dropped on the list).
pub fn group_from_folder(
    set: &AoSet,
    state: &StateData,
    name: &str,
    animations: &[NewAnimation],
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let mut ops = Vec::new();
    let folder = state_folder(set, state, mint, &mut ops);
    let group = mint();
    ops.push(AoOp::CreateFolder {
        folder: group,
        parent: folder,
        name: group_folder_name(name, order_of(state.steps.len())),
    });
    ops.extend(links(group, animations, 0));
    ops
}

/// The ops that put a step at `order`.
fn place_step(step: &Step, order: usize) -> AoOp {
    if step.is_group {
        AoOp::RenameFolder {
            folder: InventoryFolderKey::from(step.inventory_id),
            name: group_folder_name(&step.name, order_of(order)),
        }
    } else {
        AoOp::Describe {
            item: InventoryKey::from(step.inventory_id),
            description: place(order),
        }
    }
}

/// Swap a step with the one before it (`swapWithPrevious`); nothing for the
/// first.
#[must_use]
pub fn move_step_up(state: &StateData, index: usize) -> Vec<AoOp> {
    let Some(previous) = index.checked_sub(1) else {
        return Vec::new();
    };
    match (state.steps.get(previous), state.steps.get(index)) {
        (Some(before), Some(step)) => vec![place_step(step, previous), place_step(before, index)],
        _other => Vec::new(),
    }
}

/// Swap a step with the one after it (`swapWithNext`); nothing for the
/// last.
#[must_use]
pub fn move_step_down(state: &StateData, index: usize) -> Vec<AoOp> {
    move_step_up(state, index.saturating_add(1))
}

/// Remove steps (`removeAnimations`): a single step's link, a group's folder.
/// The places of the rest are renumbered by the next read.
#[must_use]
pub fn remove_steps(state: &StateData, indices: &[usize]) -> Vec<AoOp> {
    let mut links = Vec::new();
    let mut ops = Vec::new();
    for step in indices.iter().filter_map(|index| state.steps.get(*index)) {
        if step.is_group {
            ops.push(AoOp::PurgeFolder(InventoryFolderKey::from(
                step.inventory_id,
            )));
        } else {
            links.extend(step.members.iter().map(|member| member.item_id));
        }
    }
    if !links.is_empty() {
        ops.insert(0, AoOp::RemoveItems(links));
    }
    ops
}

/// Remove members of a group, the group with them when none is left.
#[must_use]
pub fn remove_members(step: &Step, members: &[usize]) -> Vec<AoOp> {
    let links: Vec<InventoryKey> = members
        .iter()
        .filter_map(|index| step.members.get(*index))
        .map(|member| member.item_id)
        .collect();
    if links.len() >= step.members.len() {
        return vec![AoOp::PurgeFolder(InventoryFolderKey::from(
            step.inventory_id,
        ))];
    }
    vec![AoOp::RemoveItems(links)]
}

/// Move a member out of its group into the list just after it
/// (`moveOutOfGroup`); the group goes with its last member.
#[must_use]
pub fn move_out_of_group(state: &StateData, step_index: usize, member: usize) -> Vec<AoOp> {
    let (Some(folder), Some(step)) = (state.folder_id, state.steps.get(step_index)) else {
        return Vec::new();
    };
    let Some(animation) = step.members.get(member) else {
        return Vec::new();
    };
    let mut ops = Vec::new();
    // Make room after the group.
    for (index, later) in state
        .steps
        .iter()
        .enumerate()
        .skip(step_index.saturating_add(1))
    {
        ops.push(place_step(later, index.saturating_add(1)));
    }
    ops.push(AoOp::Link {
        folder: InventoryFolderKey::from(folder),
        target: animation.original_id,
        name: animation.name.clone(),
        description: place(step_index.saturating_add(1)),
    });
    ops.extend(remove_members(step, &[member]));
    ops
}

/// Rename a group (`renameGroup`).
#[must_use]
pub fn rename_group(step: &Step, index: usize, name: &str) -> Vec<AoOp> {
    if !step.is_group {
        return Vec::new();
    }
    vec![AoOp::RenameFolder {
        folder: InventoryFolderKey::from(step.inventory_id),
        name: group_folder_name(name, order_of(index)),
    }]
}

/// Add an empty track to a state (`addTrack`), making the state's folder
/// first if it has none.
pub fn add_track(
    set: &AoSet,
    state: &StateData,
    mint: &mut impl FnMut() -> InventoryFolderKey,
) -> Vec<AoOp> {
    let mut ops = Vec::new();
    let folder = state_folder(set, state, mint, &mut ops);
    let track = Track::new(&next_track_name(state), sl_client_bevy::Uuid::nil());
    ops.push(AoOp::CreateFolder {
        folder: mint(),
        parent: folder,
        name: track_folder_name(&track),
    });
    ops
}

/// Add animations at the end of a track.
#[must_use]
pub fn add_to_track(track: &Track, animations: &[NewAnimation]) -> Vec<AoOp> {
    links(
        InventoryFolderKey::from(track.folder_id),
        animations,
        track.animations.len(),
    )
}

/// Remove animations of a track.
#[must_use]
pub fn remove_track_animations(track: &Track, indices: &[usize]) -> Vec<AoOp> {
    let links: Vec<InventoryKey> = indices
        .iter()
        .filter_map(|index| track.animations.get(*index))
        .map(|animation| animation.item_id)
        .collect();
    if links.is_empty() {
        return Vec::new();
    }
    vec![AoOp::RemoveItems(links)]
}

/// Remove a track and its animations (`removeTrack`).
#[must_use]
pub fn remove_track(track: &Track) -> Vec<AoOp> {
    vec![AoOp::PurgeFolder(InventoryFolderKey::from(track.folder_id))]
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    use super::*;
    use crate::set::AoState;

    /// A minting closure counting up from 100.
    fn minter() -> impl FnMut() -> InventoryFolderKey {
        let mut next = 100_u128;
        move || {
            next = next.saturating_add(1);
            InventoryFolderKey::from(Uuid::from_u128(next))
        }
    }

    /// Animation `number`, linked as link `number` to item `number + 50`.
    fn animation(number: u128) -> Animation {
        Animation {
            name: format!("anim {number}"),
            asset_id: Some(Uuid::from_u128(number.saturating_add(1000))),
            item_id: InventoryKey::from(Uuid::from_u128(number)),
            original_id: InventoryKey::from(Uuid::from_u128(number.saturating_add(50))),
            sort_order: -1,
        }
    }

    /// A walking state in folder 9 with single steps 1 and 2.
    fn walking() -> StateData {
        let mut state = StateData::new(AoState::Walking);
        state.folder_id = Some(Uuid::from_u128(9));
        state.steps = vec![Step::single(animation(1)), Step::single(animation(2))];
        state
    }

    /// Folder key `number`.
    fn folder(number: u128) -> InventoryFolderKey {
        InventoryFolderKey::from(Uuid::from_u128(number))
    }

    #[test]
    fn adding_to_a_state_without_a_folder_makes_it_first() {
        let set = AoSet::new(Uuid::from_u128(5), "Set");
        let state = StateData::new(AoState::Running);
        let new = [NewAnimation {
            item: InventoryKey::from(Uuid::from_u128(77)),
            name: "run".to_owned(),
        }];
        assert_eq!(
            add_animations(&set, &state, &new, &mut minter()),
            vec![
                AoOp::CreateFolder {
                    folder: folder(101),
                    parent: folder(5),
                    name: "Running".to_owned(),
                },
                AoOp::Link {
                    folder: folder(101),
                    target: InventoryKey::from(Uuid::from_u128(77)),
                    name: "run".to_owned(),
                    description: "0".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_clone_copies_states_and_groups() {
        let mut set = AoSet::new(Uuid::from_u128(5), "Set");
        set.sit_override = true;
        if let Some(state) = set.state_mut(AoState::Walking) {
            *state = walking();
            state.steps.push(Step {
                name: "Group 1".to_owned(),
                inventory_id: Uuid::from_u128(30),
                sort_order: 2,
                is_group: true,
                members: vec![animation(3)],
            });
        }
        let ops = new_set(folder(1), "Copy", Some(&set), &mut minter());
        assert_eq!(
            ops.first(),
            Some(&AoOp::CreateFolder {
                folder: folder(101),
                parent: folder(1),
                name: "Copy:SO".to_owned(),
            })
        );
        assert!(ops.contains(&AoOp::CreateFolder {
            folder: folder(103),
            parent: folder(102),
            name: "Group 1:OR2".to_owned(),
        }));
        assert!(ops.contains(&AoOp::Link {
            folder: folder(102),
            target: InventoryKey::from(Uuid::from_u128(52)),
            name: "anim 2".to_owned(),
            description: "1".to_owned(),
        }));
    }

    #[test]
    fn moving_swaps_two_places() {
        assert_eq!(
            move_step_down(&walking(), 0),
            vec![
                AoOp::Describe {
                    item: InventoryKey::from(Uuid::from_u128(2)),
                    description: "0".to_owned(),
                },
                AoOp::Describe {
                    item: InventoryKey::from(Uuid::from_u128(1)),
                    description: "1".to_owned(),
                },
            ]
        );
        assert_eq!(move_step_up(&walking(), 0), Vec::new());
        assert_eq!(move_step_down(&walking(), 1), Vec::new());
    }

    #[test]
    fn merging_onto_a_single_step_makes_a_group() {
        let new = [NewAnimation {
            item: InventoryKey::from(Uuid::from_u128(80)),
            name: "extra".to_owned(),
        }];
        let ops = merge_into_group(&walking(), 1, &new, &mut minter());
        assert_eq!(
            ops.first(),
            Some(&AoOp::CreateFolder {
                folder: folder(101),
                parent: folder(9),
                name: "Group 1:OR1".to_owned(),
            })
        );
        assert_eq!(
            ops.last(),
            Some(&AoOp::RemoveItems(vec![InventoryKey::from(
                Uuid::from_u128(2)
            )]))
        );
        assert_eq!(ops.len(), 4);
    }

    #[test]
    fn only_folders_whose_name_changed_are_renamed() {
        let mut set = AoSet::new(Uuid::from_u128(5), "Set");
        set.smart = true;
        let ops = folder_renames(std::slice::from_ref(&set), Some(0), |_folder| {
            Some("Set".to_owned())
        });
        assert_eq!(
            ops,
            vec![AoOp::RenameFolder {
                folder: folder(5),
                name: "Set:SM:**".to_owned(),
            }]
        );
        let unchanged = folder_renames(std::slice::from_ref(&set), Some(0), |_folder| {
            Some("Set:SM:**".to_owned())
        });
        assert_eq!(unchanged, Vec::new());
    }

    #[test]
    fn removing_the_last_member_removes_the_group() {
        let step = Step {
            name: "Group 1".to_owned(),
            inventory_id: Uuid::from_u128(30),
            sort_order: 0,
            is_group: true,
            members: vec![animation(3)],
        };
        assert_eq!(
            remove_members(&step, &[0]),
            vec![AoOp::PurgeFolder(folder(30))]
        );
    }
}
