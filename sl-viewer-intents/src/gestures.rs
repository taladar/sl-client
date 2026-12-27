//! Asking for a gesture to play, to be activated with an outfit, or to be
//! edited.
//!
//! The inventory's Play entry asks for one of these; `sl-viewer-gestures`
//! answers it. A gesture fired by its chat trigger does not come through here:
//! the chat bars ask the gesture runtime directly, since they also need the
//! line it revises.

use bevy::prelude::*;
use sl_client_bevy::{AssetKey, InventoryKey, Uuid};

use crate::NotecardSource;

/// Play the gesture `item_id`, or stop it if it is playing — the reference's
/// `LLGestureBridge::playGesture`. A gesture that is not active yet is
/// activated first and played once its asset has loaded, as the reference's
/// Play does (`setGestureLoadedCallback`); the asker sends the
/// `ActivateGestures` itself, as it does for its Activate entry, and the
/// runtime picks the activation up from it.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayGesture {
    /// The gesture's inventory item.
    pub item_id: InventoryKey,
    /// The item's gesture asset.
    pub asset_id: AssetKey,
}

/// Activate the gestures of an outfit being worn — the appearance manager's
/// call of `LLGestureMgr::activateGestures`. The gesture runtime activates
/// the ones not active yet, tells the grid in one `ActivateGestures`, and as
/// each loads turns off the active gestures sharing its trigger or its key,
/// naming them in `DeactivatedGesturesTrigger` once all have loaded.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct ActivateGesturesOfOutfit {
    /// The outfit's gesture items with their gesture assets.
    pub gestures: Vec<(InventoryKey, AssetKey)>,
}

/// Open the gesture editor on a gesture (`LLPreviewGesture`) — the
/// inventory's Open, the gestures floater's Edit and New, and the Object
/// Contents floater's Open for a gesture an object holds.
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct OpenGesture {
    /// The gesture's name, for the window's title.
    pub name: String,
    /// The gesture asset to load; nil for a gesture never saved, which opens
    /// with the reference's default steps.
    pub asset_id: Uuid,
    /// Whether its steps and description may be changed (the caller applies
    /// the permission rule: the item's modify bit, and the object's for a
    /// gesture an object holds). The trigger, the key and Active stay
    /// editable either way, as in the reference.
    pub editable: bool,
    /// Where the gesture lives, so Save writes back to the right place — the
    /// same two places as a notecard's.
    pub source: NotecardSource,
}
