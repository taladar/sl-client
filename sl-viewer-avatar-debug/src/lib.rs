//! The viewer's avatar debugging tools — the reference's Develop ▸ Avatar
//! entries that look at an avatar's appearance rather than change it:
//!
//! - [`appearance_xml`]: *Appearance To XML* (and the avatar pie's *Dump
//!   XML*), an avatar's shape written out as a `linden_genepool` archetype;
//! - [`grab_baked`]: *Grab Baked Texture*, one of our own bakes saved as a
//!   PNG, where its textures' permissions allow;
//! - [`textures`]: the avatar texture slots and *Dump Local Textures*;
//! - [`textures_floater`]: the *Avatar Textures* window (*Debug Avatar
//!   Textures*, the avatar pie's *Textures*).
//!
//! The tools that change the avatar — the rebake, the animation speed,
//! *Force Params to Default*, *Animation Info* — live with the avatar layer
//! (`sl-viewer-world-avatar`), and *Refresh Attachments* with the inventory.

#![expect(
    clippy::module_name_repetitions,
    reason = "each module owns one tool and is named for it"
)]

pub mod appearance_xml;
pub mod grab_baked;
pub mod textures;
pub mod textures_floater;

use bevy::prelude::*;

/// The plugin for the avatar debugging tools.
#[derive(Debug, Clone, Copy, Default)]
pub struct AvatarDebugPlugin;

impl Plugin for AvatarDebugPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<appearance_xml::PendingAppearanceXml>()
            .init_resource::<grab_baked::PendingGrab>()
            .init_resource::<grab_baked::GrabbableBakes>()
            .add_message::<sl_viewer_intents::DumpAppearanceXml>()
            .add_message::<grab_baked::GrabBakedTexture>()
            .add_message::<textures::DumpLocalTextures>()
            .add_message::<sl_viewer_platform::file_dialog::OpenFileDialog>()
            .add_message::<sl_viewer_platform::file_dialog::FileDialogClosed>()
            .add_message::<sl_viewer_notifications::ShowNotification>()
            .add_systems(
                Update,
                (
                    appearance_xml::ask_where_to_dump,
                    appearance_xml::write_chosen_dump,
                    grab_baked::update_grabbable_bakes,
                    grab_baked::ask_where_to_save_bake,
                    grab_baked::save_chosen_bake,
                    textures::dump_local_textures,
                ),
            )
            .add_plugins(textures_floater::AvatarTexturesFloaterPlugin);
    }
}
