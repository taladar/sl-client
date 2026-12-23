//! The residents the agent has just had something to do with.
//!
//! The reference's `LLRecentPeople` (`llrecentpeople.{h,cpp}`): an id and the
//! time of the **last** interaction with it — an IM, a nearby-chat line, an
//! offer of friendship, a teleport or an item, an answered inventory offer.
//! It is the People pane's **Recent** tab, and the answer to "who was that I
//! was just talking to", which neither the friends list nor the radar gives.
//!
//! Session-only, as the reference's is: nothing writes it to disk, so it
//! starts empty at every login.
//!
//! The reference also refuses an id that is a **group**, because two of its
//! writers hand it a session id that may be one. Every writer here hands it
//! an [`AgentKey`], and a group session is keyed by a `GroupKey`, so there is
//! no group to refuse.

use core::time::Duration;
use std::collections::BTreeMap;

use bevy::prelude::*;
use sl_client_bevy::AgentKey;

/// The recent-people list: who, and when the agent last dealt with them.
#[derive(Resource, Debug, Default)]
pub struct RecentPeople {
    /// Each resident's last interaction, as the app's elapsed real time.
    people: BTreeMap<AgentKey, Duration>,
    /// Bumped by every change, so a view rebuilds on the value it built at.
    revision: u64,
}

impl RecentPeople {
    /// File an interaction with `agent` at `at` (the app's elapsed real time),
    /// replacing an earlier one's time — the reference's `mPeople[id] = …`,
    /// "instead of insert to replace existing id->llsd["date"]". The agent
    /// itself (`own`) is refused, as `LLRecentPeople::add` refuses
    /// `gAgent.getID()`. Returns whether the interaction was filed.
    pub fn note(&mut self, agent: AgentKey, own: AgentKey, at: Duration) -> bool {
        if agent == own || agent.uuid().is_nil() {
            return false;
        }
        self.people.insert(agent, at);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// When `agent` was last dealt with, if they are on the list.
    #[must_use]
    pub fn last_interaction(&self, agent: AgentKey) -> Option<Duration> {
        self.people.get(&agent).copied()
    }

    /// Every resident on the list with their last interaction, the most
    /// recent first (ties by id, so the order is total).
    #[must_use]
    pub fn newest_first(&self) -> Vec<(AgentKey, Duration)> {
        let mut people: Vec<(AgentKey, Duration)> = self
            .people
            .iter()
            .map(|(agent, at)| (*agent, *at))
            .collect();
        people.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
        people
    }

    /// How many residents are on the list.
    #[must_use]
    pub fn len(&self) -> usize {
        self.people.len()
    }

    /// Whether nobody is on the list.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    /// The list revision — a view stores the value it last built at and
    /// rebuilds when it advances.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::RecentPeople;
    use core::time::Duration;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Uuid};

    /// The agent with id `id`.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// The agent itself and the nil id are never filed.
    #[test]
    fn the_own_agent_is_refused() {
        let own = agent(0xA);
        let mut recent = RecentPeople::default();
        assert_eq!(recent.note(own, own, Duration::from_secs(1)), false);
        assert_eq!(
            recent.note(AgentKey::from(Uuid::nil()), own, Duration::from_secs(1)),
            false
        );
        assert_eq!(recent.is_empty(), true);
        assert_eq!(recent.revision(), 0, "a refusal changes nothing");
    }

    /// A repeat interaction replaces the earlier time rather than being
    /// ignored, and moves the resident to the front.
    #[test]
    fn a_repeat_interaction_replaces_the_time() {
        let own = agent(0xA);
        let (first, second) = (agent(1), agent(2));
        let mut recent = RecentPeople::default();
        assert_eq!(recent.note(first, own, Duration::from_secs(10)), true);
        assert_eq!(recent.note(second, own, Duration::from_secs(20)), true);
        assert_eq!(
            recent.newest_first(),
            vec![
                (second, Duration::from_secs(20)),
                (first, Duration::from_secs(10))
            ]
        );
        let before = recent.revision();
        assert_eq!(recent.note(first, own, Duration::from_secs(30)), true);
        assert_eq!(recent.revision() > before, true, "the view must rebuild");
        assert_eq!(
            recent.last_interaction(first),
            Some(Duration::from_secs(30))
        );
        assert_eq!(recent.len(), 2);
        assert_eq!(
            recent.newest_first(),
            vec![
                (first, Duration::from_secs(30)),
                (second, Duration::from_secs(20))
            ]
        );
    }
}
