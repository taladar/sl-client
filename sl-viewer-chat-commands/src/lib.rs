//! The chat bar as a command line: Firestorm's `chatbar_as_cmdline.cpp`.
//!
//! A line typed into a local-chat input — the nearby chat bar or the
//! Conversations floater's Nearby tab — or said by a gesture's chat step is
//! first read as a command ([`parse()`]): a first word that is one of the
//! configured command words (`gtp`, `dd`, `calc`, … — the `FSCmdLine*`
//! settings) runs the command instead of being said, and the command's
//! result is reported as a system line in nearby chat (and, with
//! `FSCmdLineAnnounceToChannel` on, whispered on a script channel). The
//! whole thing is switched by `FSCmdLine`.
//!
//! The crate also owns the channel a line is said on ([`strip_channel`]),
//! because the reference's remembered channel (`//` repeats the last `/<n>`)
//! is shared by the chat bar and a gesture's chat step, and it says a
//! gesture's chat step ([`sl_viewer_gestures::GestureChatStep`]).
//!
//! Not here, so said as chat: the animation overrider's `cao`
//! ([[viewer-animation-overrider]]), the packager's bulk inventory commands
//! (`zdrop` … `kpackagerstop`, [[viewer-chat-bar-packager]]) and
//! `invrepair`.

pub mod calc;
mod channel;
pub mod dice;
pub mod parse;
mod report;
mod run;
pub mod settings;

#[cfg(test)]
mod tests;

use bevy::prelude::*;
use sl_client_bevy::SlCommand;
use sl_viewer_gestures::GestureChatStep;
use sl_viewer_intents::{
    BeginTeleportFlow, ClearNearbyChat, DispatchSlurl, LocalChatNotice, NearbyChatNotice,
    PlayMusicUrl, PlayParcelMediaUrl,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::{CameraRequest, SetAoSitOverride};

pub use channel::{LastChatChannel, strip_channel};
pub use parse::{ChatCommand, CommandWords, parse};
pub use run::{CommandRng, SETTING_DRAW_DISTANCE, SETTING_MAX_BANDWIDTH};
pub use settings::{SETTING_CMD_LINE, cmd_line_enabled, command_words};

/// Run a chat-bar command, written by a local-chat input for a line
/// [`parse()`] read as one (the gesture chat steps are run here directly).
#[derive(Message, Debug, Clone, PartialEq)]
pub struct RunChatCommand {
    /// The command.
    pub command: ChatCommand,
}

/// Declare the command line's settings — the viewer binary's `REGISTRARS`
/// entry.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings::register_command_line_settings(settings);
}

/// The command line: it runs the commands the chat inputs hand it and says
/// the gestures' chat steps.
#[derive(Debug, Default)]
pub struct ChatCommandsPlugin;

impl Plugin for ChatCommandsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LastChatChannel>()
            .init_resource::<CommandRng>()
            .init_resource::<run::PendingKeyNames>()
            .add_message::<RunChatCommand>()
            .add_message::<GestureChatStep>()
            .add_message::<SlCommand>()
            .add_message::<LocalChatNotice>()
            .add_message::<NearbyChatNotice>()
            .add_message::<BeginTeleportFlow>()
            .add_message::<DispatchSlurl>()
            .add_message::<ClearNearbyChat>()
            .add_message::<PlayParcelMediaUrl>()
            .add_message::<PlayMusicUrl>()
            .add_message::<SetAoSitOverride>()
            .add_message::<CameraRequest>()
            .add_systems(
                Update,
                (
                    run::say_gesture_chat,
                    run::run_chat_commands,
                    run::report_key_names,
                )
                    .chain(),
            );
    }
}
