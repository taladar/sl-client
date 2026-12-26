//! Asking for a gesture to play.
//!
//! The inventory's Play entry asks for one of these; `sl-viewer-gestures`
//! answers it. A gesture fired by its chat trigger does not come through here:
//! the chat bars ask the gesture runtime directly, since they also need the
//! line it revises.

use bevy::prelude::*;
use sl_client_bevy::{AssetKey, InventoryKey};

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
