//! The viewer's gesture runtime: the reference's `LLGestureMgr`.
//!
//! A gesture is an asset of steps — start or stop an animation, play a sound,
//! say a line, wait — with a chat word that fires it. This crate keeps the
//! account's active gestures, loads their assets, fires one from its trigger
//! in a chat line and plays its steps:
//!
//! - [`manager`] holds the active set (the login answer's `gestures` array,
//!   then every `ActivateGestures` / `DeactivateGestures` anyone sends) and
//!   the gestures playing;
//! - [`playback`] is one gesture playing, step by step;
//! - [`triggers`] finds the gesture a chat line fires and revises the line;
//! - [`keys`] is the key a gesture's asset names and the physical keys that
//!   press it;
//! - [`floater`] is the Gestures window (Comm ▸ Gestures), the list of them
//!   to activate, play, edit, rename, copy and delete.
//!
//! An outfit's gestures arrive through
//! `sl_viewer_intents::ActivateGesturesOfOutfit`; as each loads, the active
//! gestures sharing its trigger or its key are turned off and named in one
//! `DeactivatedGesturesTrigger` notice. The gesture editor previews its
//! unsaved gesture with [`PreviewGesture`] and hands its saved one back with
//! [`GestureSaved`], which is played from then on.
//!
//! The chat bars ask [`ChatGestures`] for the line to say, which fires the
//! gesture on the way; the inventory's Play asks with
//! `sl_viewer_intents::PlayGesture`; a gesture's own key fires it through the
//! input layer, which this runtime tells the chords of the loaded gestures as
//! [`GestureKeyBindings`] and which writes each press and release of one as a
//! [`GestureKeyInput`]. A gesture its key fired waits at a key-release wait
//! step until the key is let go. What a gesture does reaches the grid as
//! commands: an animation step as `AgentAnimation`, a sound step as a
//! `SoundTrigger` where the agent stands (heard back from the grid's echo, as
//! in the reference), a chat step as local chat, on the channel a leading
//! `/<number>` names.
//!
//! `FSGesturesEnabled` (per account, on by default) switches gestures off: no
//! trigger fires, no key is a gesture's, nothing plays, and what plays stops.
//! RLV's `@sendgesture` refuses a gesture's start, not its stop; a key bound
//! to a gesture stays the gesture's under it, as in the reference.

#![expect(
    clippy::module_name_repetitions,
    reason = "the types are named for what they are wherever they are used: \
              `manager::GestureManager` is the gesture manager outside this \
              crate as well"
)]

pub mod floater;
pub mod keys;
pub mod manager;
pub mod playback;
pub mod triggers;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AnimationKey, AssetKey, AssetType, CAP_VIEWER_ASSET, ChatChannel, ChatType, Command,
    GestureActivation, GestureAsset, InventoryKey, RegionCoordinates, SlCommand, SlEvent,
    SlGrantedCapabilities, SlIdentity, SlSessionEvent, TransferStatus,
};
use sl_settings::SettingValue;
use sl_viewer_intents::{ActivateGesturesOfOutfit, PlayGesture};
use sl_viewer_inventory::inventory::InventoryModel;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::rlv_gate::RlvGate;
use sl_viewer_world_api::{
    AgentRegionPosition, GestureKeyBindings, GestureKeyDispatch, GestureKeyInput,
};

use crate::manager::GestureManager;
use crate::playback::GestureAction;

/// The persisted-settings section the gesture settings live under.
const GESTURES_SECTION: &[&str] = &["gestures"];

/// Firestorm's `FSGesturesEnabled` (per account in the reference): whether
/// gestures fire and play at all.
pub const SETTING_GESTURES_ENABLED: &str = "FSGesturesEnabled";

/// The gain a gesture's sound is triggered at (`send_sound_trigger`'s `1.f`).
const SOUND_GAIN: f32 = 1.0;

/// The gesture a chat line's trigger fired, written by [`ChatGestures`] and
/// played by the runtime.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriggeredGesture {
    /// The gesture's inventory item.
    pub item_id: InventoryKey,
}

/// Preview an editor's unsaved gesture, or stop the preview — the editor's
/// Preview / Stop (`LLPreviewGesture::onClickPreview`).
#[derive(Message, Debug, Clone, PartialEq)]
pub struct PreviewGesture {
    /// The item the editor edits, which keys its preview.
    pub item_id: InventoryKey,
    /// The gesture as the editor holds it, or `None` to stop the preview.
    pub gesture: Option<GestureAsset>,
}

/// An editor saved a gesture: an active one plays the saved body from now on
/// (`LLGestureMgr::replaceGesture`).
#[derive(Message, Debug, Clone, PartialEq)]
pub struct GestureSaved {
    /// The gesture's item.
    pub item_id: InventoryKey,
    /// The asset the save made.
    pub asset_id: AssetKey,
    /// The body saved.
    pub gesture: GestureAsset,
}

/// The gesture runtime.
#[derive(Debug, Default)]
pub struct GesturesPlugin;

impl Plugin for GesturesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GestureManager>()
            .init_resource::<GestureKeyBindings>()
            .add_message::<TriggeredGesture>()
            .add_message::<PlayGesture>()
            .add_message::<PreviewGesture>()
            .add_message::<GestureSaved>()
            .add_message::<ActivateGesturesOfOutfit>()
            .add_message::<GestureKeyInput>()
            .add_message::<ShowNotification>()
            .add_message::<SlCommand>()
            .add_systems(
                Update,
                (
                    activate_outfit_gestures,
                    ingest_gesture_events,
                    request_gesture_loads,
                    publish_gesture_keys,
                    run_gestures.after(GestureKeyDispatch),
                    report_similar_gestures,
                )
                    .chain(),
            );
    }
}

/// An outfit's gestures: activate the ones not active yet, deactivating the
/// similar ones as they load, and tell the grid of them in one
/// `ActivateGestures` (the reference's `activateGestures`).
fn activate_outfit_gestures(
    mut outfits: MessageReader<ActivateGesturesOfOutfit>,
    mut manager: ResMut<GestureManager>,
    mut commands: MessageWriter<SlCommand>,
) {
    for outfit in outfits.read() {
        let activated = manager.activate_outfit(&outfit.gestures);
        if activated.is_empty() {
            continue;
        }
        commands.write(SlCommand(Command::ActivateGestures {
            gestures: activated
                .into_iter()
                .map(|(item_id, asset_id)| GestureActivation {
                    item_id,
                    asset_id: asset_id.uuid(),
                })
                .collect(),
        }));
    }
}

/// Tell the grid of the gestures an outfit's turned off, and once the outfit's
/// last gesture has loaded name them (`DeactivatedGesturesTrigger`).
fn report_similar_gestures(
    inventory: Option<Res<InventoryModel>>,
    mut manager: ResMut<GestureManager>,
    mut commands: MessageWriter<SlCommand>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let deactivated = manager.take_deactivations();
    if !deactivated.is_empty() {
        commands.write(SlCommand(Command::DeactivateGestures {
            item_ids: deactivated,
        }));
    }
    if let Some(similar) = manager.take_similar_report() {
        // One name per line, as the reference appends each with its "\n".
        let names: String = similar
            .iter()
            .map(|item| {
                let mut name = item_name(inventory.as_deref(), *item);
                name.push('\n');
                name
            })
            .collect();
        notices.write(ShowNotification::new("DeactivatedGesturesTrigger").arg("NAMES", names));
    }
}

/// The inventory name of `item`, or its id when the item is not loaded.
fn item_name(inventory: Option<&InventoryModel>, item: InventoryKey) -> String {
    inventory
        .and_then(|model| model.find_item(item))
        .map_or_else(|| item.uuid().to_string(), |info| info.name.clone())
}

/// Tell the input layer the chords of the loaded active gestures, none while
/// gestures are switched off (the reference's `triggerGesture` then lets every
/// key through to its bindings).
fn publish_gesture_keys(
    manager: Res<GestureManager>,
    settings: Option<Res<ViewerSettings>>,
    mut bindings: ResMut<GestureKeyBindings>,
) {
    let chords = if gestures_enabled(settings.as_deref()) {
        GestureKeyBindings::new(
            manager
                .key_bindings()
                .flat_map(|(key, mask)| keys::chords(key, mask)),
        )
    } else {
        GestureKeyBindings::default()
    };
    bindings.set_if_neq(chords);
}

/// Declare the gesture settings (the viewer binary's `REGISTRARS` calls it).
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        GESTURES_SECTION,
        SETTING_GESTURES_ENABLED,
        SettingValue::Bool(true),
        "setting-desc-FSGesturesEnabled",
    );
    floater::register_floater_settings(settings);
}

/// Whether gestures are switched on (a missing store or entry reads as the
/// on default).
#[must_use]
pub fn gestures_enabled(settings: Option<&ViewerSettings>) -> bool {
    settings.is_none_or(|settings| {
        settings
            .store()
            .get_bool(SETTING_GESTURES_ENABLED)
            .unwrap_or(true)
    })
}

/// What a chat bar asks before it says a local line: the reference's
/// `triggerAndReviseString` in front of `sendChatFromViewer`.
#[derive(Debug, SystemParam)]
pub struct ChatGestures<'w, 's> {
    /// The active gestures; absent in an app without the runtime, where no
    /// line fires anything.
    manager: Option<Res<'w, GestureManager>>,
    /// Whether gestures are on.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The gesture fired; absent with the manager.
    fired: Option<ResMut<'w, Messages<TriggeredGesture>>>,
    /// The pick among gestures sharing a trigger.
    rng: Local<'s, PickRng>,
}

impl ChatGestures<'_, '_> {
    /// The line to say for `line`: fires the gesture its first trigger names
    /// and returns the line revised (trimmed, possibly empty, when it is to
    /// say nothing), or `line` as it is when it fires none or gestures are
    /// off.
    pub fn revise(&mut self, line: &str) -> String {
        if !gestures_enabled(self.settings.as_deref()) {
            return line.to_owned();
        }
        let (Some(manager), Some(messages)) = (self.manager.as_deref(), self.fired.as_mut()) else {
            return line.to_owned();
        };
        let rng = &mut *self.rng;
        match triggers::trigger_and_revise(line, manager.loaded_gestures(), |n| rng.below(n)) {
            Some(fired) => {
                messages.write(TriggeredGesture {
                    item_id: fired.item,
                });
                fired.revised.trim().to_owned()
            }
            None => line.to_owned(),
        }
    }
}

/// A small xorshift generator for the pick among gestures sharing a trigger
/// (the reference's `ll_rand`), seeded from the clock on first use.
#[derive(Debug, Default)]
pub struct PickRng(u64);

impl PickRng {
    /// A number below `n` (`0` for `n` of `0`).
    fn below(&mut self, n: usize) -> usize {
        if self.0 == 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_nanos());
            self.0 = u64::from(nanos) | 1;
        }
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        usize::try_from(self.0.checked_rem(n).unwrap_or(0)).unwrap_or(0)
    }
}

/// Fold the session into the runtime: the login's active set, every
/// activation and deactivation sent, the agent's signalled animations and the
/// gesture assets as they arrive or fail.
fn ingest_gesture_events(
    mut events: MessageReader<SlEvent>,
    mut commands: MessageReader<SlCommand>,
    identity: Option<Res<SlIdentity>>,
    inventory: Option<Res<InventoryModel>>,
    time: Res<Time>,
    mut manager: ResMut<GestureManager>,
    mut notices: MessageWriter<ShowNotification>,
) {
    let now = time.elapsed_secs_f64();
    let agent = identity.as_ref().and_then(|identity| identity.agent_id);
    let mut failed = Vec::new();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ActiveGestures(active) => manager.start_session(active),
            SlSessionEvent::AvatarAnimation {
                avatar_id,
                animations,
                ..
            } if Some(*avatar_id) == agent => {
                manager.set_signalled(animations.iter().map(|anim| anim.anim_id));
            }
            SlSessionEvent::AssetReceived(asset) if asset.asset_type == AssetType::Gesture => {
                let _waited = manager.loaded(asset.id.into(), &asset.data, now);
            }
            SlSessionEvent::AssetTransferFailed {
                asset_id,
                asset_type: AssetType::Gesture,
                status,
            } => {
                for item in manager.load_failed((*asset_id).into()) {
                    failed.push((item, *status));
                }
            }
            SlSessionEvent::InventoryItemAssetReceived {
                item,
                asset_type: AssetType::Gesture,
                data,
                ..
            } => {
                if let Some(asset_id) = manager.asset_of_requested(*item) {
                    let _waited = manager.loaded(asset_id, data, now);
                }
            }
            SlSessionEvent::TransferFailed {
                item: Some(item),
                status,
                ..
            } => {
                if let Some(asset_id) = manager.asset_of_requested(*item) {
                    for item in manager.load_failed(asset_id) {
                        failed.push((item, *status));
                    }
                }
            }
            _other => {}
        }
    }
    for command in commands.read() {
        match &command.0 {
            Command::ActivateGestures { gestures } => {
                for gesture in gestures {
                    manager.activate(gesture.item_id, gesture.asset_id.into());
                }
            }
            Command::DeactivateGestures { item_ids } => {
                for item_id in item_ids {
                    manager.deactivate(*item_id);
                }
            }
            _other => {}
        }
    }
    for (item, status) in failed {
        let name = item_name(inventory.as_deref(), item);
        // `LLDelayedGestureError`: an asset the grid does not have is
        // missing, any other failure is a failure to load.
        let template = if status == TransferStatus::UnknownSource {
            "GestureMissing"
        } else {
            "UnableToLoadGesture"
        };
        notices.write(ShowNotification::new(template).arg("NAME", name));
    }
}

/// Ask for the gesture assets still to load once the region says where:
/// over `ViewerAsset` where it is granted, as the reference's asset storage
/// does, and through the item over the legacy transfer where the region has
/// refused it. Before the region's capabilities are known, nothing is asked.
fn request_gesture_loads(
    granted: Option<Res<SlGrantedCapabilities>>,
    mut manager: ResMut<GestureManager>,
    mut commands: MessageWriter<SlCommand>,
) {
    if !manager.wants_loads() {
        return;
    }
    let Some(granted) = granted else {
        return;
    };
    let over_capability = granted.grants(CAP_VIEWER_ASSET);
    if !over_capability && !granted.refuses(CAP_VIEWER_ASSET) {
        return;
    }
    for request in manager.take_load_requests() {
        commands.write(SlCommand(if over_capability {
            Command::FetchAsset {
                asset_id: request.asset_id,
                asset_type: AssetType::Gesture,
                byte_range: None,
            }
        } else {
            Command::FetchInventoryItemAsset {
                item_id: request.item_id,
                asset_id: request.asset_id,
                asset_type: AssetType::Gesture,
            }
        }));
    }
}

/// What a running gesture reads of the world to carry its steps out.
#[derive(Debug, SystemParam)]
struct StepWorld<'w, 's> {
    /// Where the agent stands, for a sound step.
    position: Option<Res<'w, AgentRegionPosition>>,
    /// RLV: `@sendgesture`, and a chat step's chat restrictions.
    rlv: RlvGate<'w, 's>,
}

/// What asks a gesture to play, stop or change, as one
/// [`SystemParam`].
#[derive(Debug, SystemParam)]
struct GestureRequests<'w, 's> {
    /// The inventory's Play.
    plays: MessageReader<'w, 's, PlayGesture>,
    /// A chat line's trigger.
    fired: MessageReader<'w, 's, TriggeredGesture>,
    /// A gesture's key.
    keyed: MessageReader<'w, 's, GestureKeyInput>,
    /// An editor's preview.
    previews: MessageReader<'w, 's, PreviewGesture>,
    /// An editor's save.
    saved: MessageReader<'w, 's, GestureSaved>,
}

/// Play what was asked for, run every playing gesture, and send what they
/// do.
fn run_gestures(
    requests: GestureRequests,
    settings: Option<Res<ViewerSettings>>,
    time: Res<Time>,
    world: StepWorld,
    mut rng: Local<PickRng>,
    mut manager: ResMut<GestureManager>,
    mut commands: MessageWriter<SlCommand>,
) {
    let GestureRequests {
        mut plays,
        mut fired,
        mut keyed,
        mut previews,
        mut saved,
    } = requests;
    let now = time.elapsed_secs_f64();
    for save in saved.read() {
        manager.replace(save.item_id, save.asset_id, save.gesture.clone());
    }
    if gestures_enabled(settings.as_deref()) {
        for preview in previews.read() {
            match &preview.gesture {
                // A preview is a play, and `@sendgesture` refuses it as one.
                Some(gesture) if world.rlv.allows(|rlv| rlv.can_play_gestures()) => {
                    manager.preview(preview.item_id, gesture, now);
                }
                Some(_refused) => {}
                None => manager.stop_preview(preview.item_id),
            }
        }
        let may_start = world.rlv.allows(|rlv| rlv.can_play_gestures());
        for play in plays.read() {
            // The inventory's Play stops a playing gesture even under
            // `@sendgesture`; only a start is refused.
            if may_start || manager.is_playing(play.item_id) {
                manager.toggle(play.item_id, play.asset_id, now);
            }
        }
        for trigger in fired.read() {
            if may_start {
                manager.play(trigger.item_id, now);
            }
        }
        for input in keyed.read() {
            let Some(key) = keys::gesture_key(input.chord.key) else {
                continue;
            };
            if !input.pressed {
                manager.release_key(key, input.chord.mask);
            } else if may_start {
                let _played = manager.trigger_key(key, input.chord.mask, now, |n| rng.below(n));
            }
        }
        manager.step_all(now);
    } else {
        plays.clear();
        fired.clear();
        keyed.clear();
        previews.clear();
        manager.stop_all();
    }
    for action in manager.take_actions() {
        match action {
            GestureAction::StartAnimation(anim) => {
                commands.write(SlCommand(Command::PlayAnimation(AnimationKey::from(anim))));
            }
            GestureAction::StopAnimation(anim) => {
                commands.write(SlCommand(Command::StopAnimation(AnimationKey::from(anim))));
            }
            GestureAction::Sound(sound) => {
                // `send_sound_trigger` sends nothing without a region.
                if let Some((region, position)) = world
                    .position
                    .as_deref()
                    .and_then(AgentRegionPosition::current)
                {
                    commands.write(SlCommand(Command::TriggerSound {
                        sound: sound.into(),
                        gain: SOUND_GAIN,
                        region_handle: region,
                        position: RegionCoordinates::new(position.x, position.y, position.z),
                    }));
                }
            }
            GestureAction::Chat(text) => {
                let (channel, message) = split_channel(&text);
                let message = message.trim();
                if !message.is_empty() {
                    commands.write_batch(
                        world
                            .rlv
                            .chat_commands(channel, ChatType::Normal, message)
                            .into_iter()
                            .map(SlCommand),
                    );
                }
            }
        }
    }
}

/// A chat step's channel: `/<number> text` (or `/<number>text`, or a negative
/// number) says `text` on that channel, anything else is local chat — the
/// reference's `stripChannelNumber`, without its `//` repeat of the last
/// channel, which a gesture has no history for.
fn split_channel(text: &str) -> (ChatChannel, &str) {
    let Some(rest) = text.strip_prefix('/') else {
        return (ChatChannel(0), text);
    };
    let (negative, digits_from) = match rest.strip_prefix('-') {
        Some(after) => (true, after),
        None => (false, rest),
    };
    let digits_len = digits_from
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits_from.len());
    let Some(digits) = digits_from.get(..digits_len).filter(|d| !d.is_empty()) else {
        return (ChatChannel(0), text);
    };
    let Ok(number) = digits.parse::<i32>() else {
        return (ChatChannel(0), text);
    };
    let message = digits_from.get(digits_len..).unwrap_or("").trim_start();
    (
        ChatChannel(if negative {
            number.saturating_neg()
        } else {
            number
        }),
        message,
    )
}

#[cfg(test)]
mod tests;
