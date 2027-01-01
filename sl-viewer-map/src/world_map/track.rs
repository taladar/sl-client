//! What the world map tracks: its lists of friends and landmarks, the map
//! following whatever is tracked, and its closing on a teleport.
//!
//! The reference's `LLFloaterWorldMap` has two combos over its search field,
//! "My Friends Online" and "My Landmarks". A pick tracks the friend or the
//! landmark and shows it once its place is known; the first entry stops the
//! tracking. The target itself is the shared [`MapTracking`], so something
//! tracked from the minimap, the radar or the inventory is selected here too.

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, AssetKey, Command, InventoryFolderKey, InventoryKey, SlCommand};

use super::{WorldMapState, WorldMapUi, WorldMapWorld, cell_and_local, origin_global, show_spot};
use crate::i18n::Translator;
use crate::inventory::inventory::{
    InventoryModel, LandmarkAction, LandmarkRequest, request_folder,
};
use crate::inventory::landmarks::{landmark_home_folders, own_landmarks};
use crate::settings::ViewerSettings;
use crate::settings::keys::world_map::SETTING_KEEP_OPEN;
use crate::social::{FriendsModel, MapTracking, TrackTarget, TrackedLandmark};
use crate::track_friend::tracked_position;
use crate::ui::UiPanelShown;
use crate::ui_combo::{
    ComboChanged, ComboSelection, ComboSpec, OpenCombos, SetComboOptions, spawn_named_combo,
};

/// The element id of the friends combo.
const FRIENDS_ELEMENT: &str = "worldmap-friends";

/// The element id of the landmarks combo.
const LANDMARKS_ELEMENT: &str = "worldmap-landmarks";

/// The first entry of the friends combo, before the locale is read.
const FRIENDS_HEAD: &str = "My Friends Online";

/// The first entry of the landmarks combo, before the locale is read.
const LANDMARKS_HEAD: &str = "My Landmarks";

/// What the entries of a combo stand for, the first one ("none") left out.
#[derive(Component, Debug)]
pub(super) struct TrackList<K: Send + Sync + 'static> {
    /// What each entry stands for.
    keys: Vec<K>,
    /// The labels, the first entry's included.
    labels: Vec<String>,
}

impl<K: Copy + PartialEq + Send + Sync + 'static> TrackList<K> {
    /// The list with nothing to pick.
    fn empty(head: &str) -> Self {
        Self {
            keys: Vec::new(),
            labels: vec![head.to_owned()],
        }
    }

    /// What the entry at `active` stands for: nothing for the first one.
    fn at(&self, active: usize) -> Option<K> {
        self.keys.get(active.checked_sub(1)?).copied()
    }

    /// The entry that stands for `key`, the first one if none does.
    fn entry_of(&self, key: Option<K>) -> usize {
        key.and_then(|key| self.keys.iter().position(|held| *held == key))
            .map_or(0, |index| index.saturating_add(1))
    }

    /// Take in `rows` under the first entry `head`; whether that changed what
    /// the list shows.
    fn set(&mut self, head: String, rows: Vec<(K, String)>) -> bool {
        let (keys, names): (Vec<K>, Vec<String>) = rows.into_iter().unzip();
        let labels: Vec<String> = core::iter::once(head).chain(names).collect();
        let changed = self.labels != labels;
        self.keys = keys;
        self.labels = labels;
        changed
    }
}

/// The friends the friends combo lists.
type FriendList = TrackList<AgentKey>;

/// The landmarks the landmarks combo lists.
type LandmarkList = TrackList<InventoryKey>;

/// Spawn the friends and the landmarks combo under `parent`.
pub(super) fn spawn_track_combos(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
) -> (Entity, Entity) {
    let mut combo = |element: &'static str, head: &str, name_key: &'static str| {
        spawn_named_combo(
            commands,
            parent,
            &ComboSpec {
                element,
                labels: &[head.to_owned()],
                active: 0,
                tab_index: 0,
                font_size,
                translate_labels: false,
            },
            name_key,
        )
    };
    let friends = combo(FRIENDS_ELEMENT, FRIENDS_HEAD, "worldmap-friends-name");
    let landmarks = combo(LANDMARKS_ELEMENT, LANDMARKS_HEAD, "worldmap-landmarks-name");
    commands
        .entity(friends)
        .insert(FriendList::empty(FRIENDS_HEAD));
    commands
        .entity(landmarks)
        .insert(LandmarkList::empty(LANDMARKS_HEAD));
    (friends, landmarks)
}

/// Track what was picked in one of the combos, and show it once its place is
/// known.
pub(super) fn pick_tracked(
    mut picks: MessageReader<ComboChanged>,
    friends: Query<&FriendList>,
    landmarks: Query<&LandmarkList>,
    inventory: Res<InventoryModel>,
    mut tracking: ResMut<MapTracking>,
    mut state: ResMut<WorldMapState>,
    mut lookups: MessageWriter<LandmarkRequest>,
) {
    for pick in picks.read() {
        if let Ok(list) = friends.get(pick.combo) {
            tracking.stop();
            if let Some(agent) = list.at(pick.active) {
                tracking.target = Some(TrackTarget::Avatar(agent));
                state.show_tracked = true;
            }
        } else if let Ok(list) = landmarks.get(pick.combo) {
            tracking.stop();
            if let Some(item) = list
                .at(pick.active)
                .and_then(|item| inventory.find_item(item))
            {
                tracking.seek_landmark(TrackedLandmark {
                    item: item.item_id,
                    asset: AssetKey::from(item.asset_id),
                });
                state.show_tracked = true;
                lookups.write(LandmarkRequest {
                    item: item.clone(),
                    action: LandmarkAction::Track,
                });
            }
        }
    }
}

/// Select what is tracked, as it moves, so that the coordinate fields and
/// Teleport are about it, and show it when a pick asked for that.
pub(super) fn follow_tracked(
    mut state: ResMut<WorldMapState>,
    tracking: Res<MapTracking>,
    world: WorldMapWorld,
) {
    let origin = origin_global(world.terrain.origin().or(world.identity.region_handle));
    let spot = tracked_position(&tracking, &world.avatars, &world.transforms, origin)
        .map(|(east, north, _up)| (east, north));
    state.tracked = spot;
    let Some(spot) = spot else {
        if tracking.target.is_none() {
            state.followed = None;
            state.show_tracked &= tracking.seeking().is_some();
        }
        return;
    };
    let (cell, local) = cell_and_local(spot);
    if state.followed != Some((cell, local)) {
        state.followed = Some((cell, local));
        state.selected = Some(cell);
        state.pending_local = Some(local);
        state.cell_check = None;
        if let Some(place) = tracking.place() {
            state.pending_height = Some(height_field(place.up));
        }
    }
    if state.show_tracked {
        state.show_tracked = false;
        show_spot(&mut state, spot);
    }
}

/// An altitude as the Z field holds it.
pub(super) const fn height_field(up: f32) -> u16 {
    let clamped = up.round().clamp(0.0, 4095.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number clamped to [0, 4095] just above"
    )]
    let out = clamped as u16;
    out
}

/// The tracked landmark, while the selection is its place as it was looked up:
/// a teleport then names the landmark itself (`LLFloaterWorldMap::teleport`).
pub(super) fn selected_landmark(
    state: &WorldMapState,
    tracking: &MapTracking,
) -> Option<TrackedLandmark> {
    let place = tracking.place()?;
    let (cell, (x, y)) = cell_and_local((place.east, place.north));
    (state.selected == Some(cell) && state.selected_local == (x, y, height_field(place.up)))
        .then_some(place.landmark)?
}

/// The two combos, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub(super) struct TrackCombos<'w, 's> {
    /// The friends combo.
    friends: Query<
        'w,
        's,
        (&'static mut FriendList, &'static mut ComboSelection),
        Without<LandmarkList>,
    >,
    /// The landmarks combo.
    landmarks: Query<
        'w,
        's,
        (&'static mut LandmarkList, &'static mut ComboSelection),
        Without<FriendList>,
    >,
}

/// Keep the two combos on the friends who can be seen on the map and on the
/// landmarks at hand, and their selection on what is tracked, while the map is
/// shown. An open list keeps its rows until it closes, so that a pick is of
/// what it shows.
pub(super) fn fill_track_lists(
    ui: Option<Res<WorldMapUi>>,
    (panels, open): (Query<&UiPanelShown>, OpenCombos),
    (friends, inventory, mut stale): (Option<Res<FriendsModel>>, Res<InventoryModel>, Local<bool>),
    tracking: Res<MapTracking>,
    translator: Translator,
    mut lists: TrackCombos,
    mut options: MessageWriter<SetComboOptions>,
) {
    *stale |= inventory.is_changed();
    let Some(ui) = ui else {
        return;
    };
    if !panels.get(ui.root).is_ok_and(|shown| shown.0) {
        return;
    }
    if let Ok((mut list, mut selection)) = lists.friends.get_mut(ui.friends_combo) {
        if !open.is_open(ui.friends_combo) {
            let rows = friends
                .as_deref()
                .map(FriendsModel::mappable)
                .unwrap_or_default();
            if list.set(translator.get("worldmap-friends-none"), rows) {
                options.write(SetComboOptions::new(ui.friends_combo, list.labels.clone()));
            }
        }
        let tracked = match tracking.target {
            Some(TrackTarget::Avatar(agent)) => Some(agent),
            Some(TrackTarget::Location { .. }) | None => None,
        };
        select(&mut selection, list.entry_of(tracked));
    }
    if let Ok((mut list, mut selection)) = lists.landmarks.get_mut(ui.landmarks_combo) {
        if !open.is_open(ui.landmarks_combo) {
            let head = translator.get("worldmap-landmarks-none");
            // The walk over the inventory is worth skipping where nothing
            // moved, which is nearly every frame.
            if (*stale || list.labels.first() != Some(&head))
                && list.set(head, landmark_rows(&inventory))
            {
                options.write(SetComboOptions::new(
                    ui.landmarks_combo,
                    list.labels.clone(),
                ));
            }
            *stale = false;
        }
        let tracked = tracking
            .place()
            .and_then(|place| place.landmark)
            .or_else(|| tracking.seeking())
            .map(|landmark| landmark.item);
        select(&mut selection, list.entry_of(tracked));
    }
}

/// The landmarks at hand by name.
fn landmark_rows(inventory: &InventoryModel) -> Vec<(InventoryKey, String)> {
    let mut rows: Vec<(InventoryKey, String)> = own_landmarks(inventory)
        .into_iter()
        .map(|item| (item.item_id, item.name.clone()))
        .collect();
    rows.sort_by_cached_key(|(item, name)| (name.to_lowercase(), item.uuid()));
    rows
}

/// Put a combo on `entry`, touching it only when it is elsewhere.
fn select(selection: &mut Mut<ComboSelection>, entry: usize) {
    if selection.active != entry {
        selection.active = entry;
    }
}

/// Ask for the folders the landmarks are in while the map is shown.
pub(super) fn fetch_landmark_folders(
    ui: Option<Res<WorldMapUi>>,
    panels: Query<Ref<UiPanelShown>>,
    mut inventory: ResMut<InventoryModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(shown) = ui.and_then(|ui| panels.get(ui.root).ok()) else {
        return;
    };
    if !shown.0 || !(shown.is_changed() || inventory.is_changed()) {
        return;
    }
    let folders: Vec<InventoryFolderKey> = landmark_home_folders(&inventory)
        .into_iter()
        .filter(|folder| inventory.needs_fetch(*folder))
        .collect();
    for folder in folders {
        request_folder(&mut inventory, folder, &mut commands);
    }
}

/// Whether `command` asks for a teleport of the agent.
const fn asks_for_teleport(command: &Command) -> bool {
    matches!(
        command,
        Command::Teleport { .. }
            | Command::TeleportViaLandmark { .. }
            | Command::AcceptTeleportLure { .. }
    )
}

/// Close the map when the agent asks to be teleported, from wherever, unless
/// `FSDoNotHideMapOnTeleport` keeps it open (`LLAgent::teleportCore`).
pub(super) fn close_on_teleport(
    mut commands: MessageReader<SlCommand>,
    settings: Res<ViewerSettings>,
    ui: Option<Res<WorldMapUi>>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let asked = commands
        .read()
        .filter(|command| asks_for_teleport(&command.0))
        .count()
        > 0;
    if !asked
        || settings
            .store()
            .get_bool(SETTING_KEEP_OPEN)
            .unwrap_or(false)
    {
        return;
    }
    if let Some(mut shown) = ui.and_then(|ui| panels.get_mut(ui.root).ok())
        && shown.0
    {
        shown.0 = false;
    }
}

#[cfg(test)]
mod tests;
