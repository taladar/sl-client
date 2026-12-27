//! The own avatar's default motions the animation overrider replaces, between
//! the overrider that decides it and the skeleton driver that plays them.
//!
//! The reference's `LLVOAvatar::startMotion` asks `AOEngine::override` for
//! the own avatar's motion and, when the overrider answers with an animation
//! of its own, asks the grid for that one and does not start the Linden motion
//! locally. The grid still signals the Linden motion (the viewer never asked
//! it to stop), so a viewer that played every signalled animation would blend
//! the default walk under the overrider's.
//!
//! `sl-viewer-ao` publishes the motions whose start it answered as
//! [`OwnMotionOverrides`], in [`OwnMotionOverrideSet`]; the skeleton driver in
//! `sl-viewer-world-avatar` runs after it and leaves those out of the own
//! avatar's signalled set.

use std::collections::BTreeSet;

use bevy::prelude::*;
use sl_client_bevy::Uuid;

/// `UseAO` (per account): whether the overrider overrides. Declared by
/// `sl-viewer-ao`; the chat bar's `cao` switches it too.
pub const SETTING_USE_AO: &str = "UseAO";

/// Switch Override Sits of the overrider's playing set: on, off, or (`None`)
/// the other way — the chat bar's `cao sit [on|off]`. Read by `sl-viewer-ao`.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetAoSitOverride(pub Option<bool>);

/// The own avatar's default motions not to play (see the module
/// documentation); empty while the overrider is off.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnMotionOverrides(BTreeSet<Uuid>);

impl OwnMotionOverrides {
    /// The overrides for exactly `motions`.
    #[must_use]
    pub fn new(motions: impl IntoIterator<Item = Uuid>) -> Self {
        Self(motions.into_iter().collect())
    }

    /// Whether `motion` is overridden, so the own avatar does not play it.
    #[must_use]
    pub fn overrides(&self, motion: Uuid) -> bool {
        self.0.contains(&motion)
    }
}

/// Where the overrider answers the own avatar's animation updates; the
/// skeleton driver reads [`OwnMotionOverrides`] after it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OwnMotionOverrideSet;
