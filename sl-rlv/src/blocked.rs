//! The **blocked-object list**: attachments an unapproved experience put on the
//! agent, which may not command the viewer.
//!
//! An experience can attach a *temporary* attachment to the agent without the
//! agent's say (`llAttachToAvatarTemp` under an experience's permission). The
//! object is then worn and owned by the agent, so its owner-say reaches the
//! viewer like any collar's, and nothing about the chat says an experience
//! put it there. RLVa answers that with a list: when the region reports that
//! an experience the user has not approved ([`RlvExperiencePolicy`]) attached
//! something, the object's **name** goes on the list; the attachment report
//! then names its id ([`RlvBlockedObjects::resolve`]), the consumer `@clear`s
//! whatever it managed to say before that, and from then on every command it
//! sends is refused with [`RlvOutcome::FailedBlocked`](crate::RlvOutcome::FailedBlocked)
//! — every one but a remove or a `@clear`, which are always let through so a
//! block can never strand a restriction on the agent.
//!
//! An entry still nameless after [`BLOCKED_OBJECT_RESOLVE_SECONDS`] is dropped
//! ([`RlvBlockedObjects::expire`]), and a blocked attachment that comes off is
//! taken off the list ([`RlvBlockedObjects::remove`]).
//!
//! Reference (Firestorm, read-only): `rlvhandler.cpp` (`addBlockedObject`,
//! `isBlockedObject`, `removeBlockedObject`, `getAttachmentResourcesCoro`,
//! `onExperienceAttach`, the guard at the top of `processCommand` and the sweep
//! at the end of `onGC`), `rlvcommon.cpp` (`RlvSettings::isAllowedExperience`
//! and the two settings it reads in `RlvSettings::initClass`).

use uuid::Uuid;

/// How long a blocked entry may wait for the attachment report to name its
/// object before it is dropped — the reference's `onGC` sweep (`300.f`).
pub const BLOCKED_OBJECT_RESOLVE_SECONDS: f64 = 300.0;

/// The `sim_access` code of a General (PG) rating (`SIM_ACCESS_PG`).
const SIM_ACCESS_PG: i32 = 13;
/// The `sim_access` code of a Moderate (Mature) rating (`SIM_ACCESS_MATURE`).
const SIM_ACCESS_MATURE: i32 = 21;
/// The `sim_access` code of an Adult rating (`SIM_ACCESS_ADULT`).
const SIM_ACCESS_ADULT: i32 = 42;

/// The reference's default `RLVaExperienceMaturityThreshold`: Mature
/// (`settings.xml`).
pub const DEFAULT_EXPERIENCE_MATURITY_THRESHOLD: i32 = 2;

/// The reference's default `RLVaBlockedExperiences`: one experience, kept
/// verbatim (`settings.xml`).
pub const DEFAULT_BLOCKED_EXPERIENCES: &str = "bfe25fb4-222c-11e5-85a2-fa4c4ccaa202";

/// Which experiences may interact with RLV through what they attach — the
/// reference's `RlvSettings::isAllowedExperience`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlvExperiencePolicy {
    /// Whether temporary attachments may interact with RLV at all
    /// (`RLVaEnableTemporaryAttachments`).
    temporary_attachments: bool,
    /// The lowest `sim_access` rating allowed, or `None` when the threshold
    /// allows nothing.
    min_maturity: Option<i32>,
    /// The blocked experience ids, as the text the user wrote.
    blocked: Vec<String>,
}

impl RlvExperiencePolicy {
    /// The policy the three settings describe.
    ///
    /// `threshold` is `RLVaExperienceMaturityThreshold`: `0` allows **no**
    /// experience, `1` General and up, `2` Moderate and up, and anything else
    /// Adult only — the reference maps every other value to Adult, a negative
    /// one included. `blocked` is `RLVaBlockedExperiences`, a `;`-separated
    /// list of ids.
    #[must_use]
    pub fn new(temporary_attachments: bool, threshold: i32, blocked: &str) -> Self {
        let min_maturity = match threshold {
            0 => None,
            1 => Some(SIM_ACCESS_PG),
            2 => Some(SIM_ACCESS_MATURE),
            _ => Some(SIM_ACCESS_ADULT),
        };
        Self {
            temporary_attachments,
            min_maturity,
            blocked: blocked.split(';').map(str::to_owned).collect(),
        }
    }

    /// Whether the experience `experience`, rated `maturity` (its
    /// `sim_access` code), may command the viewer through what it attaches.
    ///
    /// All three clauses must hold: temporary attachments are allowed at all,
    /// the threshold allows something and the rating reaches it, and the id is
    /// not on the blocked list. The list is compared as **text**, case and all,
    /// as the reference compares it: an id written in capitals there blocks
    /// nothing, and a list copied between viewers behaves the same in both.
    #[must_use]
    pub fn is_allowed(&self, experience: Uuid, maturity: i32) -> bool {
        let id = experience.to_string();
        self.temporary_attachments
            && self.min_maturity.is_some_and(|min| min <= maturity)
            && !self.blocked.contains(&id)
    }
}

/// One entry of the blocked-object list.
#[derive(Debug, Clone, PartialEq)]
pub struct RlvBlockedObject {
    /// The object, once the attachment report has named it; `None` until then,
    /// because the region's report of the attach names only the object's name.
    pub object: Option<Uuid>,
    /// The object's name, as the experience report gave it.
    pub name: String,
    /// When the entry was made, in the consumer's seconds.
    pub added_at: f64,
}

/// The objects whose commands are refused.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RlvBlockedObjects {
    /// The entries, oldest first.
    entries: Vec<RlvBlockedObject>,
}

impl RlvBlockedObjects {
    /// Block the object named `name`, whose id is not known yet, as of `now`.
    pub fn add_unresolved(&mut self, name: impl Into<String>, now: f64) {
        self.entries.push(RlvBlockedObject {
            object: None,
            name: name.into(),
            added_at: now,
        });
    }

    /// Whether commands from `object` are refused.
    #[must_use]
    pub fn is_blocked(&self, object: Uuid) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.object == Some(object))
    }

    /// Whether an entry still waits for its object's id — the reason to ask
    /// for the attachment report.
    #[must_use]
    pub fn has_unresolved(&self) -> bool {
        self.entries.iter().any(|entry| entry.object.is_none())
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> impl Iterator<Item = &RlvBlockedObject> {
        self.entries.iter()
    }

    /// The ids of every resolved entry.
    pub fn blocked_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.entries.iter().filter_map(|entry| entry.object)
    }

    /// Unblock `object`: it came off the avatar.
    pub fn remove(&mut self, object: Uuid) {
        self.entries.retain(|entry| entry.object != Some(object));
    }

    /// Drop every entry that has waited [`BLOCKED_OBJECT_RESOLVE_SECONDS`] or
    /// more for its id as of `now`. A resolved entry stays until its object
    /// comes off.
    pub fn expire(&mut self, now: f64) {
        self.entries.retain(|entry| {
            entry.object.is_some() || now - entry.added_at < BLOCKED_OBJECT_RESOLVE_SECONDS
        });
    }

    /// Name the object of the first waiting entry a scripted attachment of
    /// the attachment report matches, and answer its id so the consumer can
    /// `@clear` it.
    ///
    /// `attachments` is the report's objects as `(id, name)`, in its order.
    /// `streamed` says what the viewer knows of an id: `None` when it has not
    /// streamed the object, otherwise whether it is a temporary attachment. An
    /// object the viewer knows to be anything but a temporary attachment is
    /// skipped, as is one already blocked; one it has not streamed yet is
    /// matched, because the report can arrive before the object does. Names
    /// match exactly.
    ///
    /// Only one entry is resolved per report, as in the reference — which
    /// stops at its first match. The consumer asks again while
    /// [`has_unresolved`](Self::has_unresolved) holds.
    pub fn resolve<'name>(
        &mut self,
        attachments: impl IntoIterator<Item = (Uuid, &'name str)>,
        streamed: impl Fn(Uuid) -> Option<bool>,
    ) -> Option<Uuid> {
        for (object, name) in attachments {
            if streamed(object) == Some(false) || self.is_blocked(object) {
                continue;
            }
            if let Some(entry) = self
                .entries
                .iter_mut()
                .find(|entry| entry.object.is_none() && entry.name == name)
            {
                entry.object = Some(object);
                return Some(object);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
