//! **`#Firestorm`**: the folder in the inventory root Firestorm keeps its own
//! folders in, and the folders in it this viewer shares with it — `#AO` and
//! `#Wearable Favorites`.
//!
//! [`FirestormFolders`] finds one of them by name and makes whatever of the
//! path is missing, once its parent's contents are known. The features ask
//! through this one resource, and it makes one folder at a time, so two of
//! them looking at a fresh inventory do not each make a `#Firestorm`.

use std::collections::HashSet;

use bevy::prelude::*;
use sl_client_bevy::{
    Command, FolderInfo, FolderState, FolderType, InventoryFolder, InventoryFolderKey, SlCommand,
    SlEvent, SlSessionEvent, Uuid,
};

use crate::inventory::{InventoryIngest, InventoryModel, query_folder_page};
use crate::outfits::is_loaded;

/// The folder in the inventory root that holds Firestorm's folders
/// (`ROOT_FIRESTORM_FOLDER`).
pub const ROOT_FIRESTORM_FOLDER: &str = "#Firestorm";

/// Finds and makes the folders of `#Firestorm` (see the module documentation).
#[derive(Resource, Debug, Default)]
pub struct FirestormFolders {
    /// A folder asked for and not made yet, by its asked-for key.
    creating: Option<InventoryFolderKey>,
    /// The folders whose contents were asked for.
    asked: HashSet<InventoryFolderKey>,
}

/// The system that notes the folders made; whoever calls
/// [`FirestormFolders::find_or_create`] runs after it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FirestormFolderSet;

/// The shared folder search. Added by each feature that keeps a folder there,
/// through [`add_firestorm_folders`].
#[derive(Debug, Clone, Copy, Default)]
struct FirestormFolderPlugin;

impl Plugin for FirestormFolderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FirestormFolders>()
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_systems(
                Update,
                note_created_folders
                    .in_set(FirestormFolderSet)
                    .after(InventoryIngest),
            );
    }
}

/// Add the folder search to `app`, unless another feature has.
pub fn add_firestorm_folders(app: &mut App) {
    if !app.is_plugin_added::<FirestormFolderPlugin>() {
        app.add_plugins(FirestormFolderPlugin);
    }
}

/// The direct subfolder of `parent` named `name`.
#[must_use]
pub fn child_named(
    model: &InventoryModel,
    parent: InventoryFolderKey,
    name: &str,
) -> Option<InventoryFolderKey> {
    model
        .child_folders_of(parent)
        .iter()
        .copied()
        .find(|child| {
            model
                .folder_info(*child)
                .is_some_and(|info| info.name == name)
        })
}

impl FirestormFolders {
    /// The folder `name` in `#Firestorm`. `None` until it is known: the
    /// contents its absence is judged by are asked for, and a missing folder
    /// is made, `#Firestorm` first.
    pub fn find_or_create(
        &mut self,
        model: &InventoryModel,
        name: &str,
        commands: &mut MessageWriter<SlCommand>,
    ) -> Option<InventoryFolderKey> {
        let root = model.agent_root()?;
        let firestorm = child_named(model, root, ROOT_FIRESTORM_FOLDER);
        let found = firestorm.and_then(|firestorm| child_named(model, firestorm, name));
        if found.is_some() || self.creating.is_some() || !is_loaded(model, root) {
            return found;
        }
        match firestorm {
            None => self.create(root, ROOT_FIRESTORM_FOLDER, commands),
            Some(firestorm) if is_loaded(model, firestorm) => {
                self.create(firestorm, name, commands);
            }
            Some(firestorm) => {
                if self.asked.insert(firestorm) {
                    query_folder_page(firestorm, commands);
                }
            }
        }
        None
    }

    /// Ask for `name` in `parent`.
    fn create(
        &mut self,
        parent: InventoryFolderKey,
        name: &str,
        commands: &mut MessageWriter<SlCommand>,
    ) {
        let folder = InventoryFolderKey::from(Uuid::new_v4());
        self.creating = Some(folder);
        commands.write(SlCommand(Command::CreateInventoryFolder {
            folder_id: folder,
            parent_id: parent,
            folder_type: FolderType::None,
            name: name.to_owned(),
        }));
    }
}

/// Take a folder [`FirestormFolders`] asked for into the inventory once the
/// grid has made it, so that it is found before another is asked for.
fn note_created_folders(
    mut events: MessageReader<SlEvent>,
    mut folders: ResMut<FirestormFolders>,
    model: Option<ResMut<InventoryModel>>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(mut model) = model else {
        return;
    };
    for event in events.read() {
        let SlSessionEvent::InventoryFolderCreated { requested, folder } = &event.0 else {
            continue;
        };
        if folders.creating != Some(*requested) {
            continue;
        }
        folders.creating = None;
        merge_created_folder(&mut model, folder);
        commands.write(SlCommand(Command::QueryInventoryFolders));
    }
}

/// Put `folder`, which the grid has just made, into the inventory, without
/// waiting for the next answer that lists it. Called from a system that runs
/// after [`InventoryIngest`]: a page of the parent asked for before the folder
/// was made may arrive in the same frame, and would remove it again.
pub fn merge_created_folder(model: &mut InventoryModel, folder: &InventoryFolder) {
    if model.folder_info(folder.folder_id).is_some() {
        return;
    }
    model.merge_folders(
        &[FolderInfo {
            folder_id: folder.folder_id,
            parent_id: folder.parent_id,
            name: folder.name.clone(),
            folder_type: FolderType::from_code(folder.folder_type),
            version: folder.version,
            // Just made, so known to be empty.
            state: FolderState::Loaded {
                version: folder.version,
            },
        }],
        false,
    );
}

#[cfg(test)]
mod tests;
