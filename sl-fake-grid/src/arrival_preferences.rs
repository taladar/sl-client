//! The preferences a Second-Life-flavoured region names in the
//! `AgentStateUpdate` of an arrival, which are not the stored set.
//!
//! On aditi (2026-12-01) a session that made no `AgentPreferences` request was
//! told the General rating on its first arrival in each of two regions, and
//! the account's own Adult on its second in each. A new session started over
//! with General. With a hover height of 0.3 m stored, the push still said
//! zero, also on the second arrival (`book/src/gridspec/region-arrival.md`).

use std::collections::HashSet;
use std::sync::Arc;

use sl_proto::RegionHandle;
use sl_wire::{AgentPreferences, ObjectPermMasks};
use uuid::Uuid;

/// The next-owner mask the push names, as aditi sends it: transfer and move.
const NEXT_OWNER: i32 = 532_480;

/// The regions each login session has arrived in, grid-wide: a teleport makes
/// a new region session, and whether the agent was there before outlives it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ArrivalRecord(Arc<parking_lot::Mutex<HashSet<(Uuid, RegionHandle)>>>);

impl ArrivalRecord {
    /// Records an arrival of the login session `session` in `region` and
    /// returns the preferences its push names. Of `stored`, only the maturity
    /// preference is ever among them, and only from the second arrival on.
    pub(crate) fn arrive(
        &self,
        session: Uuid,
        region: RegionHandle,
        stored: &AgentPreferences,
    ) -> AgentPreferences {
        let first = self.0.lock().insert((session, region));
        let max_access_pref = if first {
            Some("PG".to_owned())
        } else {
            stored.max_access_pref.clone()
        };
        AgentPreferences {
            hover_height: Some(0.0),
            default_object_perm_masks: Some(ObjectPermMasks {
                group: 0,
                everyone: 0,
                next_owner: NEXT_OWNER,
            }),
            max_access_pref,
            language: Some(String::new()),
            language_is_public: Some(false),
            god_level: Some(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::RegionHandle;
    use sl_wire::AgentPreferences;
    use uuid::Uuid;

    use super::ArrivalRecord;

    /// Each session's first arrival in each region names General, a later one
    /// the stored rating, and none the stored hover height.
    #[test]
    fn only_a_return_to_a_region_names_the_stored_rating() {
        let record = ArrivalRecord::default();
        let stored = AgentPreferences {
            max_access_pref: Some("A".to_owned()),
            hover_height: Some(0.3),
            ..AgentPreferences::default()
        };
        let (here, there) = (RegionHandle(1), RegionHandle(2));
        let (login, relogin) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let named: Vec<_> = [
            (login, here),
            (login, there),
            (login, here),
            (login, there),
            (relogin, here),
        ]
        .into_iter()
        .map(|(session, region)| {
            let pushed = record.arrive(session, region, &stored);
            assert_eq!(
                pushed.hover_height.map(f64::to_bits),
                Some(0.0_f64.to_bits())
            );
            pushed.max_access_pref
        })
        .collect();
        assert_eq!(
            named,
            ["PG", "PG", "A", "A", "PG"].map(|rating| Some(rating.to_owned()))
        );
    }
}
