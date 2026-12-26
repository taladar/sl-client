//! The Received Items folder (the inventory's **inbox**, where Marketplace
//! deliveries land) and the bar that counts what is new in it.
//!
//! The reference shows the inbox as a panel below the main inventory, behind a
//! "Received Items (N)" button whose N is the number of entries that arrived
//! since the panel was last opened (`LastInventoryInboxActivity`, per account),
//! less those already selected (`deFreshify`). Firestorm adds
//! `FSShowInboxFolder` — the inbox shown in the main tree like any other
//! folder, which is its default — and `FSAlwaysShowInboxButton`, the button
//! shown even then.
//!
//! Here the button sits at the bottom of the inventory window and, rather
//! than opening a second panel, **reveals** the inbox in the main tree: with
//! `FSShowInboxFolder` off the folder is left out of the tree until the button
//! opens it, with it on the button opens and closes the folder in place.
//! Opening it stamps the last activity. A folder carries no date on the wire,
//! so a folder in the inbox counts as new when an item in it does.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use sl_client_bevy::{FolderType, InventoryFolderKey, ItemInfo, SlCommand};

use crate::i18n::{TransArgs, Translator};
use crate::inventory::{InventoryModel, RowKey, request_folder};
use sl_settings::{Scope, SettingValue};
use sl_viewer_ui_core::semantic::{Role, Semantic};

use crate::settings::ViewerSettings;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};
use crate::ui_text::set_text;

/// The settings section the Received Items settings live in.
pub const INBOX_SECTION: &[&str] = &["inventory", "received_items"];

/// Whether the inbox shows in the main tree like any other folder
/// (Firestorm's `FSShowInboxFolder`).
pub const SETTING_SHOW_INBOX_FOLDER: &str = "FSShowInboxFolder";

/// Whether the Received Items button shows even while the inbox is in the
/// tree (Firestorm's `FSAlwaysShowInboxButton`).
pub const SETTING_ALWAYS_SHOW_INBOX_BUTTON: &str = "FSAlwaysShowInboxButton";

/// When the inbox was last opened, as unix seconds, per account (the
/// reference's `LastInventoryInboxActivity`); 0 for never.
pub const SETTING_LAST_INBOX_ACTIVITY: &str = "LastInventoryInboxActivity";

/// Whether the Received Items button has the inbox open (the reference's
/// `InventoryInboxToggleState`).
pub const SETTING_INBOX_TOGGLE_STATE: &str = "InventoryInboxToggleState";

/// Register the Received Items settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        INBOX_SECTION,
        SETTING_SHOW_INBOX_FOLDER,
        SettingValue::Bool(true),
        "setting-desc-FSShowInboxFolder",
    );
    settings.register_in(
        INBOX_SECTION,
        SETTING_ALWAYS_SHOW_INBOX_BUTTON,
        SettingValue::Bool(false),
        "setting-desc-FSAlwaysShowInboxButton",
    );
    settings.register_in(
        INBOX_SECTION,
        SETTING_LAST_INBOX_ACTIVITY,
        SettingValue::U32(0),
        "setting-desc-LastInventoryInboxActivity",
    );
    settings.register_in(
        INBOX_SECTION,
        SETTING_INBOX_TOGGLE_STATE,
        SettingValue::Bool(false),
        "setting-desc-InventoryInboxToggleState",
    );
}

/// Whether an entry that arrived at `created` (unix seconds) is new against
/// the last opening at `last_activity` — every entry is while the inbox has
/// never been opened (the reference's `computeFreshness`).
#[must_use]
pub fn is_fresh(created: i64, last_activity: u32) -> bool {
    last_activity == 0 || created > i64::from(last_activity)
}

/// How many entries directly in the inbox are new and not yet looked at (the
/// reference's `getFreshItemCount`): an item by its date, a folder by its
/// newest loaded item's.
pub(crate) fn fresh_count(
    model: &InventoryModel,
    inbox: InventoryFolderKey,
    last_activity: u32,
    seen: &HashSet<RowKey>,
) -> usize {
    let fresh_item = |item: &ItemInfo| is_fresh(i64::from(item.creation_date), last_activity);
    let items = model
        .loaded_items_of(inbox)
        .iter()
        .filter(|item| !seen.contains(&RowKey::Item(item.item_id)) && fresh_item(item))
        .count();
    let folders = model
        .child_folders_of(inbox)
        .iter()
        .filter(|&&folder| {
            !seen.contains(&RowKey::Folder(folder))
                && model.subtree_items(folder).into_iter().any(fresh_item)
        })
        .count();
    items.saturating_add(folders)
}

/// What the Received Items bar knows.
#[derive(Resource, Debug, Default)]
pub struct InboxState {
    /// The button was pressed; handled on the next update.
    pub toggle_requested: bool,
    /// The inbox entries selected since they arrived: no longer new.
    seen: HashSet<RowKey>,
    /// The count last drawn, so the label is only rewritten on a change.
    drawn: Option<(usize, bool)>,
}

/// The Received Items bar under the inventory list.
#[derive(Component, Debug)]
pub(crate) struct InboxBar;

/// The Received Items button, and the label it draws its count in.
#[derive(Component, Debug)]
pub(crate) struct InboxButton {
    /// The label node.
    label: Entity,
}

/// Spawn the Received Items bar at the bottom of the inventory window's
/// `content` column.
pub(crate) fn spawn_inbox_bar(commands: &mut Commands, content: Entity, font_size: f32) {
    let bar = commands
        .spawn((
            Node {
                display: Display::None,
                padding: UiRect::top(Val::Px(4.0)),
                ..default()
            },
            InboxBar,
            Name::new("inventory-inbox-bar"),
            ChildOf(content),
        ))
        .id();
    let spawned = ui_spawn::spawn_button(
        commands,
        bar,
        // The text carries the count, so [`update_inbox`] writes it (in the
        // user's language) rather than a static key; the button is named by
        // the key below.
        ButtonSpec::bordered(
            UiLabel::literal(String::new()),
            "inventory-button:received-items",
        )
        .tab_index(8)
        .font_size(font_size),
    );
    commands
        .entity(spawned.button)
        .insert((
            InboxButton {
                label: spawned.label,
            },
            Semantic::new(Role::Button).name_key("inventory-received-items"),
        ))
        .observe(
            |_press: On<PointerPress>, state: Option<ResMut<InboxState>>| match state {
                Some(mut state) => state.toggle_requested = true,
                None => warn!("the Received Items button was pressed without an inbox state"),
            },
        );
}

/// A boolean setting, `default` when the store does not hold it.
fn setting_bool(settings: Option<&ViewerSettings>, name: &str, default: bool) -> bool {
    settings
        .and_then(|settings| settings.store().get_bool(name).ok())
        .unwrap_or(default)
}

/// The last inbox activity, 0 when unknown.
fn last_activity(settings: Option<&ViewerSettings>) -> u32 {
    settings
        .and_then(|settings| settings.store().get_u32(SETTING_LAST_INBOX_ACTIVITY).ok())
        .unwrap_or(0)
}

/// Now, as unix seconds.
fn now_unix() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u32::try_from(elapsed.as_secs()).ok())
        .unwrap_or(0)
}

/// What the bar shows, and whether the inbox is left out of the tree: the
/// button shows when the folder is not in the tree or the setting asks for it;
/// the folder is left out unless it is shown in the tree or the button has it
/// open.
#[must_use]
pub const fn bar_layout(show_folder: bool, always_button: bool, open: bool) -> (bool, bool) {
    let button = !show_folder || always_button;
    let hidden = !show_folder && !open;
    (button, hidden)
}

/// The Received Items bar's widgets.
#[derive(bevy::ecs::system::SystemParam)]
struct InboxBarUi<'w, 's> {
    /// The bars, shown or hidden.
    bars: Query<'w, 's, &'static mut Node, With<InboxBar>>,
    /// The buttons, naming their labels.
    buttons: Query<'w, 's, &'static InboxButton>,
    /// The labels' text.
    texts: Query<'w, 's, &'static mut Text>,
}

/// Keep the bar, the inbox's place in the tree and its count up to date, and
/// answer the button.
fn update_inbox(
    mut state: ResMut<InboxState>,
    mut model: ResMut<InventoryModel>,
    mut settings: Option<ResMut<ViewerSettings>>,
    selection: Res<crate::inventory::InventorySelection>,
    tr: Translator,
    mut bar: InboxBarUi,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(inbox) = model.folder_by_type(FolderType::Inbox) else {
        return;
    };
    let show_folder = setting_bool(settings.as_deref(), SETTING_SHOW_INBOX_FOLDER, true);
    let always_button = setting_bool(settings.as_deref(), SETTING_ALWAYS_SHOW_INBOX_BUTTON, false);
    let mut open = setting_bool(settings.as_deref(), SETTING_INBOX_TOGGLE_STATE, false);
    if std::mem::take(&mut state.toggle_requested) {
        open = !open;
        if let Some(settings) = settings.as_deref_mut() {
            settings.set(
                Scope::Global,
                SETTING_INBOX_TOGGLE_STATE,
                SettingValue::Bool(open),
            );
            if open {
                settings.set_account(SETTING_LAST_INBOX_ACTIVITY, SettingValue::U32(now_unix()));
            }
            settings.save_async();
        }
        model.set_expanded(inbox, open);
        if open && model.needs_fetch(inbox) {
            request_folder(&mut model, inbox, &mut commands);
        }
    }
    let (button, hidden) = bar_layout(show_folder, always_button, open);
    let hidden = hidden.then_some(inbox);
    if model.bypass_change_detection().hidden_folder() != hidden {
        model.set_hidden_folder(hidden);
    }
    // The count needs the inbox's first level.
    if button {
        let wanted: Vec<InventoryFolderKey> = std::iter::once(inbox)
            .chain(model.child_folders_of(inbox).iter().copied())
            .filter(|&folder| model.needs_fetch(folder))
            .collect();
        for folder in wanted {
            request_folder(&mut model, folder, &mut commands);
        }
    }
    // Selecting an entry in the inbox takes it off the count.
    if selection.is_changed() {
        for key in selection.keys() {
            let within = match key {
                RowKey::Folder(folder) => model.is_within(folder, inbox),
                RowKey::Item(item) => model
                    .find_item(item)
                    .is_some_and(|info| model.is_within(info.folder_id, inbox)),
            };
            if within {
                state.seen.insert(key);
            }
        }
    }
    let count = fresh_count(
        &model,
        inbox,
        last_activity(settings.as_deref()),
        &state.seen,
    );
    if state.drawn == Some((count, button)) && !tr.changed() {
        return;
    }
    state.drawn = Some((count, button));
    for mut node in &mut bar.bars {
        node.display = if button { Display::Flex } else { Display::None };
    }
    let label = if count == 0 {
        tr.get("inventory-received-items")
    } else {
        tr.format(
            "inventory-received-items-count",
            &TransArgs::new().int("count", i64::try_from(count).unwrap_or(i64::MAX)),
        )
    };
    for button in &bar.buttons {
        if let Ok(mut text) = bar.texts.get_mut(button.label) {
            set_text(&mut text, &label);
        }
    }
}

/// The Received Items plugin.
#[derive(Debug, Clone, Copy, Default)]
pub struct InboxPlugin;

impl Plugin for InboxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InboxState>()
            .add_systems(Update, update_inbox);
    }
}
