//! What the map surfaces are pointing at.
//!
//! The tracked target the minimap and (later) the world map share, and the
//! debug beacons drawn beside it, so both surfaces drive one beacon rather
//! than each keeping its own.

use std::collections::BTreeMap;

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, AssetKey, InventoryKey, ObjectKey, RegionHandle, Rotation, Vector};

/// The map tracking target, which the minimap, the world map and the in-world
/// beacon share.
///
/// Anyone may write [`target`](Self::target); what else is held here is about
/// one target, and is not answered for any other.
#[derive(Resource, Debug, Default)]
pub struct MapTracking {
    /// The current target, or `None` when not tracking.
    pub target: Option<TrackTarget>,
    /// What stands at the tracked location, when it is more than a spot.
    place: Option<TrackedPlace>,
    /// The landmark whose place is being looked up, to be tracked then.
    seeking: Option<TrackedLandmark>,
    /// Where the grid last said a tracked avatar is.
    found: Option<FoundAvatar>,
}

impl MapTracking {
    /// Track nothing.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Track `place`.
    pub fn track_place(&mut self, place: TrackedPlace) {
        *self = Self {
            target: Some(TrackTarget::Location {
                east: place.east,
                north: place.north,
                up: place.up,
            }),
            place: Some(place),
            ..Self::default()
        };
    }

    /// What stands at the tracked location, when it is more than a spot. Its
    /// height does not matter, as the world map's Z field moves it.
    #[must_use]
    pub fn place(&self) -> Option<&TrackedPlace> {
        let Some(TrackTarget::Location { east, north, .. }) = self.target else {
            return None;
        };
        self.place.as_ref().filter(|place| {
            place.east.to_bits() == east.to_bits() && place.north.to_bits() == north.to_bits()
        })
    }

    /// Track `landmark` once its place is known; until then nothing is.
    pub fn seek_landmark(&mut self, landmark: TrackedLandmark) {
        *self = Self {
            seeking: Some(landmark),
            ..Self::default()
        };
    }

    /// The landmark that is to be tracked once its place is known. None once
    /// something else is tracked.
    #[must_use]
    pub const fn seeking(&self) -> Option<TrackedLandmark> {
        if self.target.is_some() {
            return None;
        }
        self.seeking
    }

    /// Give up on the landmark `item`, whose place cannot be found.
    pub fn give_up_landmark(&mut self, item: InventoryKey) {
        if self.seeking.is_some_and(|sought| sought.item == item) {
            self.seeking = None;
        }
    }

    /// Note where the grid says the tracked avatar is. Of another avatar it
    /// says nothing.
    pub fn note_found(&mut self, found: FoundAvatar) {
        if self.target == Some(TrackTarget::Avatar(found.agent)) {
            self.found = Some(found);
        }
    }

    /// Forget where the grid said the tracked avatar is, as it is too long ago.
    pub const fn forget_found(&mut self) {
        self.found = None;
    }

    /// Where the grid last said `agent` is, if it is tracked: what a map draws
    /// while the avatar is not in view.
    #[must_use]
    pub fn found(&self, agent: AgentKey) -> Option<FoundAvatar> {
        if self.target != Some(TrackTarget::Avatar(agent)) {
            return None;
        }
        self.found.filter(|found| found.agent == agent)
    }
}

/// Something with a name at a tracked location: a landmark, an event, a parcel
/// for sale.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackedPlace {
    /// Global metres west→east.
    pub east: f64,
    /// Global metres south→north.
    pub north: f64,
    /// Its own altitude in metres.
    pub up: f32,
    /// Its name, which the beacon carries.
    pub name: String,
    /// The landmark it is, when it is one.
    pub landmark: Option<TrackedLandmark>,
}

/// A landmark being tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackedLandmark {
    /// Its inventory item.
    pub item: InventoryKey,
    /// Its asset, which a teleport to it names.
    pub asset: AssetKey,
}

/// Where the grid says an avatar is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoundAvatar {
    /// The avatar.
    pub agent: AgentKey,
    /// Global metres west→east.
    pub east: f64,
    /// Global metres south→north.
    pub north: f64,
    /// Altitude in metres, zero where the grid did not say.
    pub up: f32,
}

/// What the map is tracking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackTarget {
    /// A fixed world location (global metres).
    Location {
        /// Global metres west→east.
        east: f64,
        /// Global metres south→north.
        north: f64,
        /// Altitude in metres.
        up: f32,
    },
    /// An avatar, followed while it is known.
    Avatar(AgentKey),
}

/// One **debug beacon**: a coloured marker drawn at a world position for as long
/// as the feature that asked for it keeps asking — the reference viewer's
/// `LLViewerObjectList::addDebugBeacon`, whose callers are exactly this shape
/// (the telehub floater marking its hub and the selected spawn point, and later
/// the area-search / pathfinding lists marking a chosen object).
///
/// # Why it is not just a position
///
/// A beacon usually marks an **object**, and an object moves. The reference
/// re-derives the position every frame from the live object and only falls back
/// to the cached one when the object is not in the scene
/// (`LLFloaterTelehub::addBeacons`). This carries both, so the renderer can do
/// the same: [`anchor`](Self::anchor) names the object to follow, and
/// [`position`](Self::position) / [`rotation`](Self::rotation) are what to use
/// while it is unknown.
///
/// [`offset`](Self::offset) is applied **in the anchor's frame** — the
/// reference's `hub_pos_region + (spawn_pos * hub_rot)`, which is how a telehub
/// spawn point (stored relative to the hub) turns into a place in the region.
#[derive(Debug, Clone, PartialEq)]
pub struct DebugBeacon {
    /// The region the [`position`](Self::position) is local to.
    pub region: RegionHandle,
    /// The in-world object this beacon follows, when it marks one. Resolved
    /// against the live scene each frame; while it is unknown (out of draw
    /// distance, not yet streamed, or gone) the fallback position and rotation
    /// below are used instead.
    pub anchor: Option<ObjectKey>,
    /// The fallback region-local position, in Second Life metres.
    pub position: Vector,
    /// The fallback rotation [`offset`](Self::offset) is applied in.
    pub rotation: Rotation,
    /// An offset from the anchor (or fallback) position, in the anchor's frame.
    /// Zero for a beacon that marks the object itself.
    pub offset: Vector,
    /// The marker's colour.
    pub color: Color,
}

/// The **debug beacons** currently asked for, grouped by the feature that asked.
///
/// A feature owns one group, named by a `&'static str` it picks, and states its
/// whole set each time anything changes ([`set`](Self::set)) — the reference
/// clears every beacon each frame and lets the open floaters re-add theirs, and
/// a whole-set write is that contract without the per-frame churn. Dropping the
/// group ([`clear`](Self::clear)) is how a window that closes takes its markers
/// with it.
#[derive(Resource, Debug, Default)]
pub struct DebugBeacons {
    /// The beacons each owner is asking for, in owner order so the rendered set
    /// is stable frame to frame.
    groups: BTreeMap<&'static str, Vec<DebugBeacon>>,
}

impl DebugBeacons {
    /// State `owner`'s whole set of beacons, replacing what it asked for before.
    pub fn set(&mut self, owner: &'static str, beacons: Vec<DebugBeacon>) {
        if beacons.is_empty() {
            self.groups.remove(owner);
        } else {
            self.groups.insert(owner, beacons);
        }
    }

    /// Drop `owner`'s beacons — what a closing window does.
    pub fn clear(&mut self, owner: &'static str) {
        self.groups.remove(owner);
    }

    /// Whether `owner` is asking for any beacons.
    #[must_use]
    pub fn has(&self, owner: &'static str) -> bool {
        self.groups.contains_key(owner)
    }

    /// Every beacon asked for, in owner order.
    pub fn iter(&self) -> impl Iterator<Item = &DebugBeacon> {
        self.groups.values().flatten()
    }

    /// Whether nothing is asking for a beacon.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, AssetKey, InventoryKey, Uuid};

    use super::{FoundAvatar, MapTracking, TrackTarget, TrackedLandmark, TrackedPlace};

    /// A landmark by number.
    fn landmark(number: u128) -> TrackedLandmark {
        TrackedLandmark {
            item: InventoryKey::from(Uuid::from_u128(number)),
            asset: AssetKey::from(Uuid::from_u128(number)),
        }
    }

    /// A place's name is its own: it stays while the height is moved, and is
    /// not said of a spot tracked after it.
    #[test]
    fn a_name_is_said_of_its_own_place_only() {
        let mut tracking = MapTracking::default();
        let place = TrackedPlace {
            east: 256_010.0,
            north: 256_064.0,
            up: 22.0,
            name: "Beach".to_owned(),
            landmark: Some(landmark(1)),
        };
        tracking.track_place(place.clone());
        assert_eq!(tracking.place(), Some(&place));
        tracking.target = Some(TrackTarget::Location {
            east: 256_010.0,
            north: 256_064.0,
            up: 90.0,
        });
        assert_eq!(tracking.place(), Some(&place));
        tracking.target = Some(TrackTarget::Location {
            east: 256_011.0,
            north: 256_064.0,
            up: 90.0,
        });
        assert_eq!(tracking.place(), None);
    }

    /// A landmark is sought until something is tracked, or it is given up; one
    /// given up late does not end the search for another.
    #[test]
    fn a_landmark_is_sought_until_something_else_is_tracked() {
        let mut tracking = MapTracking::default();
        tracking.seek_landmark(landmark(1));
        tracking.give_up_landmark(landmark(2).item);
        assert_eq!(tracking.seeking(), Some(landmark(1)));
        tracking.target = Some(TrackTarget::Avatar(AgentKey::from(Uuid::from_u128(9))));
        assert_eq!(tracking.seeking(), None);
        tracking.seek_landmark(landmark(1));
        tracking.give_up_landmark(landmark(1).item);
        assert_eq!(tracking.seeking(), None);
    }

    /// Where an avatar was found is said of the tracked one only.
    #[test]
    fn a_found_position_is_of_the_tracked_avatar() {
        let at = |number: u128| FoundAvatar {
            agent: AgentKey::from(Uuid::from_u128(number)),
            east: 1.0,
            north: 2.0,
            up: 0.0,
        };
        let mut tracking = MapTracking::default();
        tracking.note_found(at(1));
        assert_eq!(tracking.found(at(1).agent), None);
        tracking.target = Some(TrackTarget::Avatar(at(1).agent));
        tracking.note_found(at(2));
        assert_eq!(tracking.found(at(1).agent), None);
        tracking.note_found(at(1));
        assert_eq!(tracking.found(at(1).agent), Some(at(1)));
        tracking.target = Some(TrackTarget::Avatar(at(2).agent));
        assert_eq!(tracking.found(at(2).agent), None);
    }
}
