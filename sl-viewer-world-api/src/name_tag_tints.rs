//! The colours other layers give a resident's **name tag**, held below both the
//! layers that decide them and the one that draws the tag.
//!
//! The reference colours a tag in `LLVOAvatar::getNameTagColor` from two sources
//! the avatar layer here does not own: the resident's **contact set**
//! (`LGGContactSets::hasFriendColorThatShouldShow`, when the user asked for
//! contact-set colours on tags) and a **minimap mark** (`LLNetMap::
//! getAvatarMarkColor`, which wins over everything). Both live in layers that
//! sit above the avatar layer — the contact sets with the people panel, the
//! marks with the minimap — so they publish what they decide here and the tag
//! composer reads it, the way the name cache carries a contact set's aliases.

use bevy::prelude::*;
use std::collections::HashMap;
use std::ops::DerefMut;

use sl_client_bevy::AgentKey;

/// The tag colours decided outside the avatar layer, per resident.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct NameTagTints {
    /// The contact-set colour each resident's tag takes — already filtered by
    /// the user's choice to colour tags by contact set, so an entry here is
    /// one the tag shows.
    contact_sets: HashMap<AgentKey, Color>,
    /// The colour each resident is marked with on the minimap.
    marks: HashMap<AgentKey, Color>,
}

impl NameTagTints {
    /// The contact-set colour `agent`'s tag shows, if any.
    #[must_use]
    pub fn contact_set(&self, agent: AgentKey) -> Option<Color> {
        self.contact_sets.get(&agent).copied()
    }

    /// The minimap mark colour `agent`'s tag shows, if any.
    #[must_use]
    pub fn mark(&self, agent: AgentKey) -> Option<Color> {
        self.marks.get(&agent).copied()
    }

    /// Replace the contact-set colours, touching nothing when they are the same
    /// (so a reader's change detection stays quiet).
    pub fn set_contact_sets(
        this: &mut impl DerefMut<Target = Self>,
        colors: HashMap<AgentKey, Color>,
    ) {
        if this.contact_sets != colors {
            this.contact_sets = colors;
        }
    }

    /// Replace the minimap mark colours, touching nothing when they are the
    /// same.
    pub fn set_marks(this: &mut impl DerefMut<Target = Self>, colors: HashMap<AgentKey, Color>) {
        if this.marks != colors {
            this.marks = colors;
        }
    }
}
