//! The viewer's client-side animation overrider: Firestorm's AO
//! (`aoengine.cpp`, `aoset.cpp`, the `animation_overrider` floater of
//! `ao.cpp`).
//!
//! An animation override replaces the default motions the grid plays on the
//! own avatar — stand, walk, sit, fly, … — with animations of the resident's
//! own. A scripted AO does it with an attachment; this one does it in the
//! viewer, so it costs the region no script time and needs nothing worn:
//!
//! - [`set`] is one animation set: per state, a list of steps (one animation
//!   or a group playing together) and any number of tracks cycling beside it;
//! - [`folders`] is how a set lives in the inventory, under `#Firestorm/#AO`,
//!   so it travels with the account and Firestorm reads the same sets;
//! - [`tree`] reads the sets back out of the inventory, whenever it changes;
//! - [`engine`] is the overrider itself: told each default motion the grid
//!   starts or stops, it answers with the animation that replaces it;
//! - [`edit`] is what each edit of a set comes to in the inventory, carried
//!   out in order by [`ops`];
//! - [`import`] reads a ZHAO-II / Firestorm notecard into a new set;
//! - [`floater`] is the AO window (World ▸ Animation Overrider, the toolbar's
//!   AO button), in its small and its full form.
//!
//! `UseAO` (per account) switches the overrider on; `cao on` / `cao off` in
//! the chat bar and the toolbar button set it. `LockAOFolders` (per account,
//! on) keeps the inventory's own commands from moving, renaming or deleting
//! anything under `#AO`, as the reference does. `FSCurrentAOState` remembers
//! the playing set and each state's step across sessions.

#![expect(
    clippy::module_name_repetitions,
    reason = "the types are named for what they are wherever they are used: \
              `engine::AoEngine` is the overrider outside this crate as well"
)]

pub mod edit;
pub mod engine;
pub mod floater;
pub mod folders;
pub mod import;
pub mod ops;
mod runtime;
pub mod set;
pub mod tree;

use bevy::prelude::*;
use sl_client_bevy::{InventoryFolderKey, InventoryKey};
use sl_settings::SettingValue;
use sl_viewer_settings::ViewerSettings;

pub use runtime::AoRuntime;

use crate::engine::CycleMode;
use crate::set::AoState;

/// The persisted-settings section the overrider's settings live under.
const AO_SECTION: &[&str] = &["animation_overrider"];

pub use sl_viewer_world_api::SETTING_USE_AO;

/// `UseAOStands` (per account): whether the stands play. Switching the
/// overrider on turns it on again; the LSL bridge's `<clientAO>` switches it.
pub const SETTING_STANDS: &str = "UseAOStands";

/// `PauseAO` (per account): the overrider held off while `UseAO` stays on,
/// the LSL bridge's `<clientAO state=off>`.
pub const SETTING_PAUSE: &str = "PauseAO";

/// `UseFullAOInterface` (per account): whether the AO window shows its full
/// form rather than its small one.
pub const SETTING_FULL_INTERFACE: &str = "UseFullAOInterface";

/// `LockAOFolders` (per account): whether the inventory's own commands may
/// not change anything under `#AO`.
pub const SETTING_LOCK_FOLDERS: &str = "LockAOFolders";

/// `FSCurrentAOState` (per account): the set playing and each state's step,
/// restored at the next login.
pub const SETTING_CURRENT_STATE: &str = "FSCurrentAOState";

/// Declare the overrider's settings (the viewer binary's `REGISTRARS` calls
/// it).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        AO_SECTION,
        SETTING_USE_AO,
        SettingValue::Bool(false),
        "setting-desc-UseAO",
    );
    settings.register_in(
        AO_SECTION,
        SETTING_STANDS,
        SettingValue::Bool(true),
        "setting-desc-UseAOStands",
    );
    settings.register_in(
        AO_SECTION,
        SETTING_PAUSE,
        SettingValue::Bool(false),
        "setting-desc-PauseAO",
    );
    settings.register_in(
        AO_SECTION,
        SETTING_FULL_INTERFACE,
        SettingValue::Bool(false),
        "setting-desc-UseFullAOInterface",
    );
    settings.register_in(
        AO_SECTION,
        SETTING_LOCK_FOLDERS,
        SettingValue::Bool(true),
        "setting-desc-LockAOFolders",
    );
    settings.register_in(
        AO_SECTION,
        SETTING_CURRENT_STATE,
        SettingValue::String(String::new()),
        "setting-desc-FSCurrentAOState",
    );
}

/// Whether the overrider is switched on (`UseAO`).
#[must_use]
pub fn use_ao(settings: Option<&ViewerSettings>) -> bool {
    setting_on(settings, SETTING_USE_AO, false)
}

/// Switch the overrider on or off for this account (`UseAO`), as the
/// toolbar's checkbox and the chat bar's `cao` do.
pub fn set_use_ao(settings: &mut ViewerSettings, on: bool) {
    settings.set_account(SETTING_USE_AO, SettingValue::Bool(on));
}

/// Whether a boolean setting is on, `default` where the store or the entry is
/// missing.
fn setting_on(settings: Option<&ViewerSettings>, name: &str, default: bool) -> bool {
    settings.map_or(default, |settings| {
        settings.store().get_bool(name).unwrap_or(default)
    })
}

/// Where an added animation goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddTarget {
    /// The end of the state's list.
    List,
    /// Onto a step: a single one becomes a group, a group gains them.
    Step(usize),
    /// The end of a track.
    Track(usize),
}

/// One row of a state's list the AO window acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RowRef {
    /// A step (a single animation or a group).
    Step(usize),
    /// A member of a group step.
    Member(usize, usize),
    /// An animation of a track.
    Track(usize, usize),
}

/// What the AO window, the chat bar and the toolbar ask of the overrider.
#[derive(Message, Debug, Clone, PartialEq)]
pub enum AoRequest {
    /// Play set `0` (`selectSet`).
    SelectSet(usize),
    /// Make a set the default, or none.
    SetDefault(Option<usize>),
    /// Step the current state on or back.
    Cycle(CycleMode),
    /// Play a row of `state` of the current set (a double-click).
    Play {
        /// The state.
        state: AoState,
        /// The row.
        row: RowRef,
    },
    /// Override Sits on a set.
    OverrideSits(usize, bool),
    /// Be smart on a set.
    Smart(usize, bool),
    /// Disable Stands in Mouselook on a set.
    MouselookStands(usize, bool),
    /// A state's (or, with `track`, a track's) Cycle.
    StateCycle {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// A track of it, or the list.
        track: Option<usize>,
        /// The value.
        value: bool,
    },
    /// A state's (or a track's) Randomize order.
    StateRandom {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// A track of it, or the list.
        track: Option<usize>,
        /// The value.
        value: bool,
    },
    /// A state's (or a track's) cycle time, in seconds.
    StateCycleTime {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// A track of it, or the list.
        track: Option<usize>,
        /// The value.
        seconds: f32,
    },
    /// A new set, empty or a copy of the current one.
    NewSet {
        /// Its name.
        name: String,
        /// Whether it copies the current set.
        clone: bool,
    },
    /// Remove a set.
    RemoveSet(usize),
    /// Rename a set.
    RenameSet(usize, String),
    /// Add animation items to a state.
    AddAnimations {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// Where.
        target: AddTarget,
        /// The animation items (links resolved).
        items: Vec<InventoryKey>,
    },
    /// Add a folder's animations as a group, or to a track.
    AddFolder {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// A track to pour them into, or a new group.
        track: Option<usize>,
        /// The folder.
        folder: InventoryFolderKey,
    },
    /// Move a step up or down.
    MoveStep {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// The step.
        step: usize,
        /// Up (or down).
        up: bool,
    },
    /// Remove rows.
    RemoveRows {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// The rows.
        rows: Vec<RowRef>,
    },
    /// Move a group's member out into the list.
    MoveOutOfGroup {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// The group step.
        step: usize,
        /// The member.
        member: usize,
    },
    /// Rename a group.
    RenameGroup {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// The group step.
        step: usize,
        /// Its new name.
        name: String,
    },
    /// Add an empty track to a state.
    AddTrack {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
    },
    /// Remove a track.
    RemoveTrack {
        /// The set.
        set: usize,
        /// The state.
        state: AoState,
        /// The track.
        track: usize,
    },
    /// Read every set again from the inventory (Reload).
    Reload,
    /// Import a notecard as a new set.
    Import(InventoryKey),
}

/// The overrider: its runtime and its window.
#[derive(Debug, Default)]
pub struct AoPlugin;

impl Plugin for AoPlugin {
    fn build(&self, app: &mut App) {
        runtime::build(app);
        app.add_plugins(floater::AoFloaterPlugin);
    }
}
