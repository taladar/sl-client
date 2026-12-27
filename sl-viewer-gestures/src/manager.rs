//! The active gestures and the ones playing: the reference's `LLGestureMgr`
//! (`mActive`, `mPlaying`), without its session.
//!
//! A gesture is **active** from the login answer's `gestures` array or an
//! `ActivateGestures` until a `DeactivateGestures`, as the reference's map
//! holds it, and it plays only once its asset has loaded. Loading is asked
//! for here and carried out by the caller, which reports the bytes or the
//! failure back. A body that does not decode, like OpenSim's one zero byte for
//! a gesture nobody has saved yet, leaves the gesture active but silent — the
//! reference drops it from its map, while here the inventory keeps showing it
//! active, which it is on the grid — and a failed fetch names the gesture to
//! the caller, which says so as the reference's `LLDelayedGestureError` does.
//!
//! An outfit's gestures are activated together ([`GestureManager::activate_outfit`],
//! the reference's `activateGestures`): each one, once it loads, turns off the
//! active gestures sharing its trigger or its key, and once the last of them
//! has loaded the ones turned off are named to the caller. An editor's
//! preview of an unsaved gesture plays beside the saved gestures, keyed by
//! the item it edits, and a saved gesture's new body replaces the loaded one.

use std::collections::{BTreeMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{AssetKey, GestureActivation, GestureAsset, GestureKey, InventoryKey, Uuid};
use sl_viewer_world_api::KeyMask;

use crate::playback::{GestureAction, Playback};

/// Where an active gesture's asset stands.
#[derive(Debug, Clone)]
enum Load {
    /// Not asked for yet: the region's asset capability is not known.
    Waiting,
    /// Asked for.
    Requested,
    /// Decoded and ready to play.
    Loaded(GestureAsset),
    /// Fetched but unreadable, or never fetchable: it cannot play.
    Unplayable,
}

/// One active gesture.
#[derive(Debug, Clone)]
struct Active {
    /// The gesture asset the item names.
    asset_id: AssetKey,
    /// Where its asset stands.
    load: Load,
    /// Play it as soon as it loads (the inventory's Play on a gesture that
    /// was not active yet, the reference's `setGestureLoadedCallback`).
    play_when_loaded: bool,
    /// Activated with an outfit: once it loads, the active gestures sharing
    /// its trigger or key are turned off (`LLLoadInfo::mDeactivateSimilar`).
    deactivate_similar: bool,
}

/// A gesture fetch to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadRequest {
    /// The item, for a fetch through the item.
    pub item_id: InventoryKey,
    /// The asset.
    pub asset_id: AssetKey,
}

/// The gesture runtime's state.
#[derive(Resource, Debug, Default)]
pub struct GestureManager {
    /// The active gestures, by item (ordered, as the reference's map is).
    active: BTreeMap<InventoryKey, Active>,
    /// The gestures playing, by item.
    playing: BTreeMap<InventoryKey, Playback>,
    /// The agent's animations as the simulator last stated them.
    signalled: HashSet<Uuid>,
    /// What playing, stopping and deactivating asked of the grid, not yet
    /// carried out.
    outbox: Vec<GestureAction>,
    /// The unsaved gestures an editor previews, by the item it edits.
    previews: BTreeMap<InventoryKey, Playback>,
    /// How many of the last outfit's gestures have not loaded (or failed)
    /// yet (`mLoadingCount`).
    outfit_loading: usize,
    /// The gestures the last outfit's turned off for sharing a trigger or a
    /// key (`mDeactivateSimilarNames`, by item).
    similar_deactivated: Vec<InventoryKey>,
    /// Gestures turned off here to be told to the grid
    /// (`DeactivateGestures`), not yet sent.
    deactivations: Vec<InventoryKey>,
}

impl GestureManager {
    /// A new login's active set, which replaces the last session's; nothing
    /// plays.
    pub fn start_session(&mut self, active: &[GestureActivation]) {
        self.active.clear();
        self.playing.clear();
        self.signalled.clear();
        self.outbox.clear();
        self.previews.clear();
        self.outfit_loading = 0;
        self.similar_deactivated.clear();
        self.deactivations.clear();
        for gesture in active {
            self.activate(gesture.item_id, gesture.asset_id.into());
        }
    }

    /// Mark `item_id` active with its gesture `asset_id`. An active gesture
    /// stays as it is, as in the reference.
    pub fn activate(&mut self, item_id: InventoryKey, asset_id: AssetKey) {
        self.active.entry(item_id).or_insert_with(|| Active {
            asset_id,
            load: if asset_id.uuid().is_nil() {
                // An item naming no asset has nothing to load or play.
                Load::Unplayable
            } else {
                Load::Waiting
            },
            play_when_loaded: false,
            deactivate_similar: false,
        });
    }

    /// Activate an outfit's gestures together (`LLGestureMgr::activateGestures`
    /// from the appearance manager): each one not active yet becomes active,
    /// and once it loads turns off the active gestures sharing its trigger or
    /// its key. Returns the ones newly activated, for the caller to tell the
    /// grid in one `ActivateGestures`; the ones already active stay as they
    /// are.
    pub fn activate_outfit(
        &mut self,
        gestures: &[(InventoryKey, AssetKey)],
    ) -> Vec<(InventoryKey, AssetKey)> {
        let mut activated: Vec<(InventoryKey, AssetKey)> = Vec::new();
        for &(item_id, asset_id) in gestures {
            if self.is_active(item_id) || activated.iter().any(|(item, _)| *item == item_id) {
                continue;
            }
            self.activate(item_id, asset_id);
            if let Some(active) = self.active.get_mut(&item_id)
                && !matches!(active.load, Load::Unplayable)
            {
                active.deactivate_similar = true;
            }
            activated.push((item_id, asset_id));
        }
        self.outfit_loading = self
            .active
            .values()
            .filter(|active| active.deactivate_similar)
            .count();
        self.similar_deactivated.clear();
        activated
    }

    /// Mark `item_id` inactive, stopping it if it plays.
    pub fn deactivate(&mut self, item_id: InventoryKey) {
        self.stop(item_id);
        if self
            .active
            .remove(&item_id)
            .is_some_and(|active| active.deactivate_similar)
        {
            self.outfit_loading = self.outfit_loading.saturating_sub(1);
        }
    }

    /// Whether `item_id` is active (`isGestureActive`).
    #[must_use]
    pub fn is_active(&self, item_id: InventoryKey) -> bool {
        self.active.contains_key(&item_id)
    }

    /// The asset the active gesture `item_id` plays, when it is active.
    #[must_use]
    pub fn asset_of(&self, item_id: InventoryKey) -> Option<AssetKey> {
        self.active.get(&item_id).map(|active| active.asset_id)
    }

    /// The active gestures' items.
    pub fn active_items(&self) -> impl Iterator<Item = InventoryKey> + '_ {
        self.active.keys().copied()
    }

    /// The loaded gesture `item_id`, when it is active and has loaded.
    #[must_use]
    pub fn gesture(&self, item_id: InventoryKey) -> Option<&GestureAsset> {
        match &self.active.get(&item_id)?.load {
            Load::Loaded(gesture) => Some(gesture),
            Load::Waiting | Load::Requested | Load::Unplayable => None,
        }
    }

    /// Whether `item_id` is active but its asset has not arrived yet (the
    /// gestures floater's "Loading...").
    #[must_use]
    pub fn is_loading(&self, item_id: InventoryKey) -> bool {
        self.active
            .get(&item_id)
            .is_some_and(|active| matches!(active.load, Load::Waiting | Load::Requested))
    }

    /// A saved gesture's new asset (`replaceGesture`): the active gesture
    /// `item_id` stops if it plays and plays `gesture`, the body just saved,
    /// from now on. An inactive one is left alone.
    pub fn replace(&mut self, item_id: InventoryKey, asset_id: AssetKey, gesture: GestureAsset) {
        self.stop(item_id);
        if let Some(active) = self.active.get_mut(&item_id) {
            active.asset_id = asset_id;
            active.load = Load::Loaded(gesture);
            active.play_when_loaded = false;
        }
    }

    /// The gestures turned off here for sharing a trigger or a key with an
    /// outfit's, to be told to the grid.
    pub fn take_deactivations(&mut self) -> Vec<InventoryKey> {
        core::mem::take(&mut self.deactivations)
    }

    /// Once every gesture of the last outfit has loaded or failed, the ones
    /// they turned off, when there were any (`DeactivatedGesturesTrigger`);
    /// asked once.
    pub fn take_similar_report(&mut self) -> Option<Vec<InventoryKey>> {
        if self.outfit_loading > 0 || self.similar_deactivated.is_empty() {
            return None;
        }
        Some(core::mem::take(&mut self.similar_deactivated))
    }

    /// The outfit gesture `item_id` loaded as `gesture`: turn off every other
    /// loaded active gesture with the same non-empty trigger, or the same key
    /// and modifiers (`deactivateSimilarGestures`).
    fn deactivate_similar(&mut self, item_id: InventoryKey, gesture: &GestureAsset) {
        let similar: Vec<InventoryKey> = self
            .loaded_gestures()
            .filter(|&(other_id, other)| {
                other_id != item_id
                    && ((!other.trigger.is_empty() && other.trigger == gesture.trigger)
                        || (other.key != GestureKey::NONE
                            && other.key == gesture.key
                            && other.mask == gesture.mask))
            })
            .map(|(other_id, _other)| other_id)
            .collect();
        for other_id in similar {
            self.deactivate(other_id);
            self.deactivations.push(other_id);
            self.similar_deactivated.push(other_id);
        }
    }

    /// An outfit gesture finished loading, well or not.
    fn outfit_gesture_done(&mut self, item_id: InventoryKey) {
        if let Some(active) = self.active.get_mut(&item_id)
            && core::mem::take(&mut active.deactivate_similar)
        {
            self.outfit_loading = self.outfit_loading.saturating_sub(1);
        }
    }

    /// Preview the unsaved `gesture` an editor of `item_id` holds from its
    /// first step at `now` (the editor's Preview, `LLPreviewGesture::onClickPreview`),
    /// starting again if it previews.
    pub fn preview(&mut self, item_id: InventoryKey, gesture: &GestureAsset, now: f64) {
        self.stop_preview(item_id);
        let mut playback = Playback::new(gesture.steps.clone(), false);
        if playback.step(now, &self.signalled, &mut self.outbox) {
            self.previews.insert(item_id, playback);
        }
    }

    /// Stop the preview of `item_id`'s editor, if it plays.
    pub fn stop_preview(&mut self, item_id: InventoryKey) {
        if let Some(playback) = self.previews.remove(&item_id) {
            playback.stop(&mut self.outbox);
        }
    }

    /// Whether `item_id`'s editor previews its gesture.
    #[must_use]
    pub fn is_previewing(&self, item_id: InventoryKey) -> bool {
        self.previews.contains_key(&item_id)
    }

    /// The fetches to send now, each asset once, and mark them asked for.
    pub fn take_load_requests(&mut self) -> Vec<LoadRequest> {
        let mut requests: Vec<LoadRequest> = Vec::new();
        for (&item_id, active) in &mut self.active {
            if matches!(active.load, Load::Waiting) {
                active.load = Load::Requested;
                if !requests.iter().any(|req| req.asset_id == active.asset_id) {
                    requests.push(LoadRequest {
                        item_id,
                        asset_id: active.asset_id,
                    });
                }
            }
        }
        requests
    }

    /// Whether any fetch waits to be sent.
    #[must_use]
    pub fn wants_loads(&self) -> bool {
        self.active
            .values()
            .any(|active| matches!(active.load, Load::Waiting))
    }

    /// The asset `asset_id` arrived as `body`: every gesture asked for under it
    /// decodes, and the ones waiting for it start to play at `now`. Returns
    /// whether any gesture was waiting for it.
    pub fn loaded(&mut self, asset_id: AssetKey, body: &[u8], now: f64) -> bool {
        let decoded = GestureAsset::from_bytes(body);
        let mut any = false;
        let mut to_play = Vec::new();
        let mut finished = Vec::new();
        for (&item_id, active) in &mut self.active {
            if active.asset_id != asset_id || !matches!(active.load, Load::Requested) {
                continue;
            }
            any = true;
            finished.push(item_id);
            match &decoded {
                Ok(gesture) => {
                    active.load = Load::Loaded(gesture.clone());
                    if active.play_when_loaded {
                        active.play_when_loaded = false;
                        to_play.push(item_id);
                    }
                }
                Err(error) => {
                    warn!(
                        "gesture {item_id:?}: unable to load gesture asset {asset_id:?}: {error}"
                    );
                    active.load = Load::Unplayable;
                }
            }
        }
        for item_id in finished {
            let from_outfit = self
                .active
                .get(&item_id)
                .is_some_and(|active| active.deactivate_similar);
            if from_outfit
                && let Ok(gesture) = &decoded
                // Still active: an earlier gesture of the same outfit may have
                // turned this one off.
                && self.is_active(item_id)
            {
                self.deactivate_similar(item_id, gesture);
            }
            self.outfit_gesture_done(item_id);
        }
        for item_id in to_play {
            self.play(item_id, now);
        }
        any
    }

    /// The asset `asset_id` could not be fetched: returns the gestures it was
    /// asked for, which cannot play.
    pub fn load_failed(&mut self, asset_id: AssetKey) -> Vec<InventoryKey> {
        let mut failed = Vec::new();
        for (&item_id, active) in &mut self.active {
            if active.asset_id == asset_id && matches!(active.load, Load::Requested) {
                active.load = Load::Unplayable;
                active.play_when_loaded = false;
                failed.push(item_id);
            }
        }
        for &item_id in &failed {
            self.outfit_gesture_done(item_id);
        }
        failed
    }

    /// The gesture `item_id`'s fetch through its item failed: returns its
    /// asset, when it was asked for, so the other items naming it fail too.
    #[must_use]
    pub fn asset_of_requested(&self, item_id: InventoryKey) -> Option<AssetKey> {
        self.active
            .get(&item_id)
            .filter(|active| matches!(active.load, Load::Requested))
            .map(|active| active.asset_id)
    }

    /// The simulator's statement of the agent's animations.
    pub fn set_signalled(&mut self, animations: impl IntoIterator<Item = Uuid>) {
        self.signalled = animations.into_iter().collect();
    }

    /// Play the active gesture `item_id` from its first step at `now`
    /// (`playGesture`), starting again if it plays. One that has not loaded
    /// yet plays once it does; one that cannot play, or is not active, does
    /// nothing.
    pub fn play(&mut self, item_id: InventoryKey, now: f64) {
        self.start(item_id, now, false);
    }

    /// Fire the gesture bound to `key` with exactly `mask` at `now`
    /// (`triggerGesture`): one of the loaded active gestures bound to the
    /// chord, picked by `pick` (given how many, returning an index), plays as
    /// fired by its key. A gesture waiting for its key to be let go is not
    /// fired again. Returns whether one played.
    pub fn trigger_key(
        &mut self,
        key: GestureKey,
        mask: KeyMask,
        now: f64,
        pick: impl FnOnce(usize) -> usize,
    ) -> bool {
        let matching: Vec<InventoryKey> = self
            .loaded_gestures()
            .filter(|(item_id, gesture)| {
                bound_to(gesture, key, mask)
                    && !self
                        .playing
                        .get(item_id)
                        .is_some_and(Playback::waits_for_key_release)
            })
            .map(|(item_id, _gesture)| item_id)
            .collect();
        let picked = pick(matching.len());
        let Some(&item_id) = matching.get(picked).or_else(|| matching.first()) else {
            return false;
        };
        self.start(item_id, now, true);
        true
    }

    /// The key `key` held with `mask` was let go (`triggerGestureRelease`):
    /// every gesture bound to the chord that plays may go on past its wait
    /// for the key.
    pub fn release_key(&mut self, key: GestureKey, mask: KeyMask) {
        for (item_id, playback) in &mut self.playing {
            let bound = self.active.get(item_id).is_some_and(|active| {
                matches!(&active.load, Load::Loaded(gesture) if bound_to(gesture, key, mask))
            });
            if bound {
                playback.release_key();
            }
        }
    }

    /// The key and modifier mask of every loaded active gesture bound to a
    /// key.
    pub fn key_bindings(&self) -> impl Iterator<Item = (GestureKey, u32)> + '_ {
        self.loaded_gestures()
            .filter(|(_item_id, gesture)| gesture.key != GestureKey::NONE)
            .map(|(_item_id, gesture)| (gesture.key, gesture.mask))
    }

    /// Play `item_id` from its first step at `now`, fired by its key when
    /// `by_key`.
    fn start(&mut self, item_id: InventoryKey, now: f64, by_key: bool) {
        let Some(active) = self.active.get_mut(&item_id) else {
            return;
        };
        match &active.load {
            Load::Loaded(gesture) => {
                // Restarted as the reference's `reset` does: what the earlier
                // run asked for is forgotten, not stopped.
                let mut playback = Playback::new(gesture.steps.clone(), by_key);
                if playback.step(now, &self.signalled, &mut self.outbox) {
                    self.playing.insert(item_id, playback);
                } else {
                    self.playing.remove(&item_id);
                }
            }
            Load::Waiting | Load::Requested => active.play_when_loaded = true,
            Load::Unplayable => {}
        }
    }

    /// The inventory's Play (`LLGestureBridge::playGesture`): stop `item_id`
    /// if it plays, otherwise play it, activating it first when it is not
    /// active.
    pub fn toggle(&mut self, item_id: InventoryKey, asset_id: AssetKey, now: f64) {
        if self.is_playing(item_id) {
            self.stop(item_id);
        } else {
            self.activate(item_id, asset_id);
            self.play(item_id, now);
        }
    }

    /// Whether `item_id` plays (`isGesturePlaying`).
    #[must_use]
    pub fn is_playing(&self, item_id: InventoryKey) -> bool {
        self.playing.contains_key(&item_id)
    }

    /// Stop `item_id` if it plays (`stopGesture`).
    pub fn stop(&mut self, item_id: InventoryKey) {
        if let Some(playback) = self.playing.remove(&item_id) {
            playback.stop(&mut self.outbox);
        }
    }

    /// Stop every gesture that plays (the reference's update while gestures
    /// are switched off).
    pub fn stop_all(&mut self) {
        let items: Vec<InventoryKey> = self.playing.keys().copied().collect();
        for item_id in items {
            self.stop(item_id);
        }
        let previews: Vec<InventoryKey> = self.previews.keys().copied().collect();
        for item_id in previews {
            self.stop_preview(item_id);
        }
    }

    /// Run every playing gesture at `now` (`LLGestureMgr::update`), dropping
    /// the ones that ended.
    pub fn step_all(&mut self, now: f64) {
        let signalled = &self.signalled;
        let outbox = &mut self.outbox;
        self.playing
            .retain(|_item, playback| playback.step(now, signalled, outbox));
        self.previews
            .retain(|_item, playback| playback.step(now, signalled, outbox));
    }

    /// What the gestures asked of the grid since the last call.
    pub fn take_actions(&mut self) -> Vec<GestureAction> {
        core::mem::take(&mut self.outbox)
    }

    /// The loaded gestures, for their triggers.
    pub fn loaded_gestures(&self) -> impl Iterator<Item = (InventoryKey, &GestureAsset)> + Clone {
        self.active
            .iter()
            .filter_map(|(&item_id, active)| match &active.load {
                Load::Loaded(gesture) => Some((item_id, gesture)),
                Load::Waiting | Load::Requested | Load::Unplayable => None,
            })
    }
}

/// Whether `gesture` is bound to `key` with exactly `mask`.
fn bound_to(gesture: &GestureAsset, key: GestureKey, mask: KeyMask) -> bool {
    key != GestureKey::NONE && gesture.key == key && KeyMask::from_bits(gesture.mask) == mask
}

#[cfg(test)]
mod tests {
    use super::{GestureManager, LoadRequest};
    use crate::playback::GestureAction;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AnimationStepFlags, AssetKey, GestureActivation, GestureAsset, GestureKey, GestureStep,
        InventoryKey, Uuid, WaitStepFlags,
    };
    use sl_viewer_world_api::KeyMask;

    /// The item `n`.
    fn item(n: u128) -> InventoryKey {
        InventoryKey::from(Uuid::from_u128(n))
    }

    /// The asset `n`.
    fn asset(n: u128) -> AssetKey {
        AssetKey::from(Uuid::from_u128(n))
    }

    /// A wave gesture: start an animation, wait for it, say a line.
    fn wave_body(anim: Uuid) -> Vec<u8> {
        GestureAsset {
            key: GestureKey::NONE,
            mask: 0,
            trigger: "/wave".to_owned(),
            replacement: String::new(),
            steps: vec![
                GestureStep::Animation {
                    name: "wave".to_owned(),
                    asset_id: anim,
                    flags: AnimationStepFlags::START,
                },
                GestureStep::Wait {
                    seconds: 0.0,
                    flags: WaitStepFlags::ALL_ANIMATIONS,
                },
                GestureStep::Chat {
                    text: "bye".to_owned(),
                    flags: 0,
                },
            ],
        }
        .to_bytes()
        .unwrap_or_default()
    }

    /// A manager with gesture 1 (asset 10) active from the login.
    fn logged_in() -> GestureManager {
        let mut manager = GestureManager::default();
        manager.start_session(&[GestureActivation {
            item_id: item(1),
            asset_id: asset(10).uuid(),
        }]);
        manager
    }

    /// The login's gestures are fetched once each, and only once.
    #[test]
    fn gestures_are_fetched_once_per_asset() {
        let mut manager = logged_in();
        manager.activate(item(2), asset(10));
        manager.activate(item(3), asset(30));
        assert!(manager.wants_loads());
        assert_eq!(
            manager.take_load_requests(),
            vec![
                LoadRequest {
                    item_id: item(1),
                    asset_id: asset(10)
                },
                LoadRequest {
                    item_id: item(3),
                    asset_id: asset(30)
                }
            ]
        );
        assert!(!manager.wants_loads());
        assert_eq!(manager.take_load_requests(), vec![]);
    }

    /// A loaded gesture's trigger is offered and it plays.
    #[test]
    fn a_loaded_gesture_plays() {
        let anim = Uuid::from_u128(0xA);
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &wave_body(anim), 0.0));
        assert_eq!(
            manager
                .loaded_gestures()
                .map(|(key, gesture)| (key, gesture.trigger.clone()))
                .collect::<Vec<_>>(),
            vec![(item(1), "/wave".to_owned())]
        );
        manager.play(item(1), 0.0);
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StartAnimation(anim)]
        );
        manager.set_signalled([anim]);
        manager.step_all(1.0);
        manager.set_signalled([]);
        manager.step_all(2.0);
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::Chat("bye".to_owned())]
        );
    }

    /// The inventory's Play on an inactive gesture activates it and plays it
    /// once it loads; a second Play while it plays stops it.
    #[test]
    fn play_activates_then_toggles() {
        let anim = Uuid::from_u128(0xA);
        let mut manager = GestureManager::default();
        manager.toggle(item(5), asset(50), 0.0);
        assert_eq!(manager.take_actions(), vec![]);
        assert_eq!(
            manager.take_load_requests(),
            vec![LoadRequest {
                item_id: item(5),
                asset_id: asset(50)
            }]
        );
        assert!(manager.loaded(asset(50), &wave_body(anim), 1.0));
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StartAnimation(anim)]
        );
        manager.toggle(item(5), asset(50), 2.0);
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StopAnimation(anim)]
        );
    }

    /// Deactivating a playing gesture stops its animations.
    #[test]
    fn deactivating_stops_a_playing_gesture() {
        let anim = Uuid::from_u128(0xA);
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &wave_body(anim), 0.0));
        manager.play(item(1), 0.0);
        let _started = manager.take_actions();
        manager.deactivate(item(1));
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StopAnimation(anim)]
        );
        assert_eq!(manager.loaded_gestures().count(), 0);
    }

    /// An unreadable body (OpenSim's one zero byte) leaves the gesture silent.
    #[test]
    fn an_unreadable_body_cannot_play() {
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &[0], 0.0));
        manager.play(item(1), 0.0);
        assert_eq!(manager.take_actions(), vec![]);
        assert_eq!(manager.loaded_gestures().count(), 0);
    }

    /// A failed fetch names every gesture asked for under the asset.
    #[test]
    fn a_failed_fetch_names_its_gestures() {
        let mut manager = logged_in();
        manager.activate(item(2), asset(10));
        let _requests = manager.take_load_requests();
        assert_eq!(manager.asset_of_requested(item(2)), Some(asset(10)));
        assert_eq!(manager.load_failed(asset(10)), vec![item(1), item(2)]);
        assert_eq!(manager.asset_of_requested(item(2)), None);
    }

    /// An item naming no asset is active but asks for nothing.
    #[test]
    fn a_nil_asset_asks_for_nothing() {
        let mut manager = GestureManager::default();
        manager.activate(item(1), AssetKey::from(Uuid::nil()));
        assert!(!manager.wants_loads());
    }

    /// A gesture bound to `Shift+F2` that starts `anim`, waits for the key to
    /// be let go, and stops it.
    fn hold_body(anim: Uuid) -> Vec<u8> {
        GestureAsset {
            key: GestureKey(0xA2),
            mask: KeyMask::SHIFT.bits(),
            trigger: String::new(),
            replacement: String::new(),
            steps: vec![
                GestureStep::Animation {
                    name: "hold".to_owned(),
                    asset_id: anim,
                    flags: AnimationStepFlags::START,
                },
                GestureStep::Wait {
                    seconds: 0.0,
                    flags: WaitStepFlags::KEY_RELEASE,
                },
                GestureStep::Animation {
                    name: "hold".to_owned(),
                    asset_id: anim,
                    flags: AnimationStepFlags::STOP,
                },
            ],
        }
        .to_bytes()
        .unwrap_or_default()
    }

    /// A key fires the gesture bound to its exact chord, which holds until
    /// the key is let go and is not fired again meanwhile.
    #[test]
    fn a_key_fires_its_gesture_until_let_go() {
        let anim = Uuid::from_u128(0xB);
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &hold_body(anim), 0.0));
        assert_eq!(
            manager.key_bindings().collect::<Vec<_>>(),
            vec![(GestureKey(0xA2), KeyMask::SHIFT.bits())]
        );
        assert!(!manager.trigger_key(GestureKey(0xA2), KeyMask::NONE, 0.0, |_| 0));
        assert!(manager.trigger_key(GestureKey(0xA2), KeyMask::SHIFT, 0.0, |_| 0));
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StartAnimation(anim)]
        );
        // Waiting for its key, the gesture is not fired again.
        assert!(!manager.trigger_key(GestureKey(0xA2), KeyMask::SHIFT, 0.5, |_| 0));
        manager.step_all(1.0);
        assert_eq!(manager.take_actions(), vec![]);
        manager.release_key(GestureKey(0xA2), KeyMask::SHIFT);
        manager.step_all(1.1);
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StopAnimation(anim)]
        );
        assert!(!manager.is_playing(item(1)));
    }

    /// Among gestures sharing a chord, the pick chooses which plays.
    #[test]
    fn the_pick_chooses_among_a_chord() {
        let (first, second) = (Uuid::from_u128(0xB), Uuid::from_u128(0xC));
        let mut manager = logged_in();
        manager.activate(item(2), asset(20));
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &hold_body(first), 0.0));
        assert!(manager.loaded(asset(20), &hold_body(second), 0.0));
        let mut offered = 0;
        assert!(
            manager.trigger_key(GestureKey(0xA2), KeyMask::SHIFT, 0.0, |n| {
                offered = n;
                1
            })
        );
        assert_eq!(offered, 2);
        assert!(manager.is_playing(item(2)) && !manager.is_playing(item(1)));
    }

    /// A gesture with `trigger`, bound to `Shift+F2` when `keyed`, that says a
    /// line.
    fn simple_body(trigger: &str, keyed: bool) -> Vec<u8> {
        GestureAsset {
            key: if keyed {
                GestureKey(0xA2)
            } else {
                GestureKey::NONE
            },
            mask: if keyed { KeyMask::SHIFT.bits() } else { 0 },
            trigger: trigger.to_owned(),
            replacement: String::new(),
            steps: vec![GestureStep::Chat {
                text: "hi".to_owned(),
                flags: 0,
            }],
        }
        .to_bytes()
        .unwrap_or_default()
    }

    /// An outfit's gesture turns off, once it loads, the active gestures
    /// sharing its trigger or its key, and the outfit names them once all of
    /// its gestures have loaded.
    #[test]
    fn an_outfit_turns_off_similar_gestures() {
        let mut manager = logged_in();
        manager.activate(item(2), asset(20));
        manager.activate(item(3), asset(30));
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &simple_body("/hi", false), 0.0));
        assert!(manager.loaded(asset(20), &simple_body("", true), 0.0));
        assert!(manager.loaded(asset(30), &simple_body("/other", false), 0.0));
        // Gesture 1 is already active and stays as it is.
        assert_eq!(
            manager.activate_outfit(&[
                (item(1), asset(10)),
                (item(4), asset(40)),
                (item(5), asset(50))
            ]),
            vec![(item(4), asset(40)), (item(5), asset(50))]
        );
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(40), &simple_body("/hi", false), 1.0));
        assert_eq!(manager.take_deactivations(), vec![item(1)]);
        assert!(!manager.is_active(item(1)));
        // One of the outfit's gestures has not loaded yet.
        assert_eq!(manager.take_similar_report(), None);
        assert!(manager.loaded(asset(50), &simple_body("", true), 1.0));
        assert_eq!(manager.take_deactivations(), vec![item(2)]);
        assert_eq!(manager.take_similar_report(), Some(vec![item(1), item(2)]));
        assert_eq!(manager.take_similar_report(), None);
        assert!(manager.is_active(item(3)));
    }

    /// A gesture activated alone turns nothing off.
    #[test]
    fn a_single_activation_keeps_similar_gestures() {
        let mut manager = logged_in();
        manager.activate(item(2), asset(20));
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &simple_body("/hi", false), 0.0));
        assert!(manager.loaded(asset(20), &simple_body("/hi", false), 0.0));
        assert_eq!(manager.take_deactivations(), vec![]);
        assert!(manager.is_active(item(1)) && manager.is_active(item(2)));
    }

    /// An outfit gesture that fails to load still ends the outfit.
    #[test]
    fn a_failed_outfit_gesture_ends_the_outfit() {
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &simple_body("/hi", false), 0.0));
        let _new = manager.activate_outfit(&[(item(4), asset(40)), (item(5), asset(50))]);
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(40), &simple_body("/hi", false), 1.0));
        assert_eq!(manager.take_similar_report(), None);
        assert_eq!(manager.load_failed(asset(50)), vec![item(5)]);
        assert_eq!(manager.take_similar_report(), Some(vec![item(1)]));
    }

    /// A preview plays an unsaved gesture beside the saved one and stops on
    /// request.
    #[test]
    fn a_preview_plays_and_stops() {
        let anim = Uuid::from_u128(0xA);
        let mut manager = GestureManager::default();
        let gesture = GestureAsset::from_bytes(&wave_body(anim));
        assert!(gesture.is_ok());
        if let Ok(gesture) = gesture {
            manager.preview(item(7), &gesture, 0.0);
        }
        assert!(manager.is_previewing(item(7)));
        assert!(!manager.is_playing(item(7)));
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StartAnimation(anim)]
        );
        manager.stop_preview(item(7));
        assert!(!manager.is_previewing(item(7)));
        assert_eq!(
            manager.take_actions(),
            vec![GestureAction::StopAnimation(anim)]
        );
    }

    /// A saved gesture plays its new body, without a fetch.
    #[test]
    fn a_saved_gesture_replaces_the_loaded_one() {
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &simple_body("/hi", false), 0.0));
        let saved = GestureAsset::from_bytes(&simple_body("/hello", false));
        assert!(saved.is_ok());
        if let Ok(saved) = saved {
            manager.replace(item(1), asset(11), saved);
        }
        assert_eq!(
            manager
                .gesture(item(1))
                .map(|gesture| gesture.trigger.as_str()),
            Some("/hello")
        );
        assert!(!manager.wants_loads());
        // An inactive item is left alone.
        if let Ok(saved) = GestureAsset::from_bytes(&simple_body("/x", false)) {
            manager.replace(item(9), asset(90), saved);
        }
        assert!(!manager.is_active(item(9)));
    }

    /// A new login forgets the last session's gestures.
    #[test]
    fn a_new_login_replaces_the_set() {
        let mut manager = logged_in();
        let _requests = manager.take_load_requests();
        assert!(manager.loaded(asset(10), &wave_body(Uuid::from_u128(0xA)), 0.0));
        manager.start_session(&[]);
        assert_eq!(manager.loaded_gestures().count(), 0);
        assert!(!manager.wants_loads());
    }
}
