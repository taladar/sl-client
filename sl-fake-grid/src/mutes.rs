//! The mute (block) list: each avatar's list, held by the grid (a `MuteStore`
//! on its `GridCore`, so it outlives a login) and answered by a responder
//! (`run_mutes_responder`) on each session.
//!
//! What each live grid answers was measured by the `mute-list` conformance
//! case on aditi and the local OpenSim (2026-10-16,
//! `book/src/gridspec/friends.md` § Mute list), and every divergence is a
//! field of [`MutesPolicy`]:
//!
//! | | Second Life | OpenSim |
//! | --- | --- | --- |
//! | what an entry is keyed by ([`MuteKeying`]) | its id: a second mute under another name renames it, a removal under any name removes it | its id and name: a second name files a second entry, a removal needs the exact name |
//! | a by-name entry's flags in the file ([`ByNameFlagsField`]) | left empty, `…\|` | written, `…\|0` |
//!
//! Both grids answer a read of an empty list with `emptymutelist` whatever
//! CRC it names, a read naming the CRC of the list's file with
//! `UseCachedMuteList`, and any other read with a `MuteListUpdate` and the
//! file over `Xfer`; keep no mute of oneself; answer no edit; and enforce
//! nothing — everything a muted resident sends is delivered.
//!
//! OpenSim's order is its code rather than the census, which cannot tell it
//! apart from what it measured: its MySQL store (`MuteList`, whose only key is
//! `UNIQUE(AgentID, MuteID, MuteName)`) lists an agent's entries in the order
//! of that key, under its case-insensitive collation, not in the order they
//! were added, and the census added its entries in that order.
//!
//! Not modelled: OpenSim's `MuteListModule` refusing an agent mute of an
//! administrator (the estate owner, or a god account) by sending the list
//! back. It is read from the code, not measured, and the fake conformance
//! grid's primary avatar is its estate owner, which the live grids' is not, so
//! the `instant-messages` census's mute of that avatar would be refused here
//! and kept there.

use std::collections::HashMap;
use std::sync::Arc;

use sl_proto::{
    ByNameFlagsField, MuteEntry, MuteType, ServerEvent, SimSession, mute_list_crc, mute_list_file,
};
use sl_types::key::AgentKey;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::driver::SharedSim;
use crate::runtime::GridCore;
use crate::social::warn_on;

/// What a grid keys an entry of the mute list by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuteKeying {
    /// Second Life: one entry an id (a by-name entry, whose id is nil, one a
    /// name). A second mute of the id renames the entry in place and sets its
    /// flags; a removal under any name removes it. The list is in the order
    /// the entries were added.
    ById,
    /// OpenSim's MySQL store: one entry an id and name, the name compared
    /// without regard to ASCII case or trailing spaces. A second mute under
    /// the same pair sets its flags; one under another name files another
    /// entry; a removal removes only the entry of its exact pair. The list is
    /// in the order of that key.
    ByIdAndName,
}

/// How a grid keeps and serves the mute list ([`ImitatedGrid::mutes_policy`](crate::ImitatedGrid::mutes_policy)).
#[expect(
    clippy::module_name_repetitions,
    reason = "read where it is used, `ImitatedGrid::mutes_policy`, beside the other \
              policies, where a bare `Policy` would say nothing"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MutesPolicy {
    /// What an entry is keyed by.
    pub keying: MuteKeying,
    /// How the file writes a by-name entry's flags.
    pub by_name_flags: ByNameFlagsField,
}

/// The name a mute entry is compared by under [`MuteKeying::ByIdAndName`]:
/// MySQL's case-insensitive, pad-space collation, as far as ASCII goes.
fn collated(name: &str) -> String {
    name.trim_end_matches(' ').to_ascii_lowercase()
}

/// Whether `entry` is the one an edit naming `id` and `name` addresses under
/// `keying`.
fn addresses(keying: MuteKeying, entry: &MuteEntry, id: Uuid, name: &str) -> bool {
    match keying {
        MuteKeying::ById if id.is_nil() => entry.id.is_nil() && entry.name == name,
        MuteKeying::ById => entry.id == id,
        MuteKeying::ByIdAndName => entry.id == id && collated(&entry.name) == collated(name),
    }
}

/// Every avatar's mute list, kept across its logins.
#[derive(Debug, Default)]
pub(crate) struct MuteStore {
    /// Each avatar's entries, in the order its grid lists them.
    lists: HashMap<AgentKey, Vec<MuteEntry>>,
}

impl MuteStore {
    /// `agent`'s entries, in the order the file lists them.
    pub(crate) fn entries(&self, agent: AgentKey) -> &[MuteEntry] {
        self.lists.get(&agent).map_or(&[], Vec::as_slice)
    }

    /// Adds `entry` to `agent`'s list or changes the entry it addresses.
    pub(crate) fn update(&mut self, agent: AgentKey, entry: MuteEntry, keying: MuteKeying) {
        let list = self.lists.entry(agent).or_default();
        if let Some(kept) = list
            .iter_mut()
            .find(|kept| addresses(keying, kept, entry.id, &entry.name))
        {
            *kept = entry;
            return;
        }
        match keying {
            MuteKeying::ById => list.push(entry),
            MuteKeying::ByIdAndName => {
                let key = (entry.id, collated(&entry.name));
                let at = list.partition_point(|kept| (kept.id, collated(&kept.name)) < key);
                list.insert(at, entry);
            }
        }
    }

    /// Removes the entry of `agent`'s list that `id` and `name` address, if
    /// there is one.
    pub(crate) fn remove(&mut self, agent: AgentKey, id: Uuid, name: &str, keying: MuteKeying) {
        if let Some(list) = self.lists.get_mut(&agent) {
            list.retain(|kept| !addresses(keying, kept, id, name));
        }
    }
}

/// The `Xfer` file name `agent`'s list is offered under (OpenSim's
/// `"mutes" + AgentId`).
fn file_name(agent: AgentKey) -> String {
    format!("mutes{}", agent.uuid())
}

/// Answers a read of `entries` that named `cached_crc`: `emptymutelist` for
/// an empty list, `UseCachedMuteList` where the CRC is the file's, the file
/// otherwise.
fn send_list(
    sim: &mut SimSession,
    agent: AgentKey,
    entries: &[MuteEntry],
    cached_crc: u32,
    policy: MutesPolicy,
    now: std::time::Instant,
) {
    if entries.is_empty() {
        warn_on(sim.send_empty_mute_list(now), "an empty mute list");
        return;
    }
    let file = mute_list_file(entries, policy.by_name_flags).into_bytes();
    if mute_list_crc(&file) == cached_crc {
        warn_on(sim.send_use_cached_mute_list(now), "a current mute list");
    } else {
        warn_on(
            sim.send_mute_list_update(&file_name(agent), file, now),
            "a mute list",
        );
    }
}

/// Answers the mute-list requests one session's client sends, for as long as
/// the session lasts.
pub(crate) async fn run_mutes_responder(core: Arc<GridCore>, shared: SharedSim) {
    let agent = shared.state.lock().await.avatar.agent_id;
    let mut events = shared.subscribe_events();
    let mut closed_rx = shared.closed_tx.subscribe();
    let mut shutdown_rx = shared.shutdown_rx.clone();
    loop {
        if *closed_rx.borrow_and_update() || *shutdown_rx.borrow_and_update() {
            break;
        }
        let received = tokio::select! {
            received = events.recv() => received,
            changed = closed_rx.changed() => {
                if changed.is_err() || *closed_rx.borrow() {
                    break;
                }
                continue;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
        };
        match received {
            Ok(event) => answer(&core, &shared, agent, event).await,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!("mute-list responder missed {missed} events");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Answers one mute-list request; any other event is not this responder's.
async fn answer(core: &GridCore, shared: &SharedSim, agent: AgentKey, event: ServerEvent) {
    let policy = core.mutes_policy;
    match event {
        ServerEvent::RequestMuteList { cached_crc } => {
            let entries = core.mutes.lock().entries(agent).to_vec();
            let now = shared.now();
            shared
                .with_state(|state| {
                    send_list(&mut state.sim, agent, &entries, cached_crc, policy, now);
                })
                .await;
        }
        // Neither grid keeps a mute of oneself.
        ServerEvent::UpdateMuteListEntry(entry)
            if !(entry.mute_type == MuteType::Agent && entry.id == agent.uuid()) =>
        {
            core.mutes.lock().update(agent, entry, policy.keying);
        }
        ServerEvent::RemoveMuteListEntry { id, name } => {
            core.mutes.lock().remove(agent, id, &name, policy.keying);
        }
        _other => {}
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::{MuteEntry, MuteFlags, MuteType};
    use sl_types::key::AgentKey;
    use uuid::Uuid;

    use super::{MuteKeying, MuteStore};

    /// An entry.
    fn entry(id: u128, name: &str, mute_type: MuteType, flags: u32) -> MuteEntry {
        MuteEntry {
            id: Uuid::from_u128(id),
            name: name.to_owned(),
            mute_type,
            flags: MuteFlags(flags),
        }
    }

    /// The names and flags of `agent`'s list, in order.
    fn rows(store: &MuteStore, agent: AgentKey) -> Vec<(u128, String, u32)> {
        store
            .entries(agent)
            .iter()
            .map(|entry| (entry.id.as_u128(), entry.name.clone(), entry.flags.0))
            .collect()
    }

    /// Avatar A, whose list the tests keep.
    fn a() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA))
    }

    #[test]
    fn second_life_keys_an_entry_by_its_id() {
        let mut store = MuteStore::default();
        let keying = MuteKeying::ById;
        store.update(a(), entry(9, "B User", MuteType::Agent, 0), keying);
        store.update(a(), entry(9, "B User", MuteType::Agent, 14), keying);
        store.update(a(), entry(9, "Other Name", MuteType::Agent, 0), keying);
        store.update(a(), entry(0, "By Name", MuteType::ByName, 0), keying);
        assert_eq!(
            rows(&store, a()),
            vec![
                (9, "Other Name".to_owned(), 0),
                (0, "By Name".to_owned(), 0)
            ]
        );
        store.remove(a(), Uuid::from_u128(9), "Never The Name", keying);
        store.remove(a(), Uuid::nil(), "Not By Name", keying);
        assert_eq!(rows(&store, a()), vec![(0, "By Name".to_owned(), 0)]);
        store.remove(a(), Uuid::nil(), "By Name", keying);
        assert_eq!(rows(&store, a()), vec![]);
    }

    #[test]
    fn opensim_keys_an_entry_by_its_id_and_name_and_lists_them_in_that_order() {
        let mut store = MuteStore::default();
        let keying = MuteKeying::ByIdAndName;
        store.update(a(), entry(9, "B User", MuteType::Agent, 0), keying);
        store.update(a(), entry(9, "b user ", MuteType::Agent, 14), keying);
        store.update(a(), entry(9, "Other Name", MuteType::Agent, 0), keying);
        store.update(a(), entry(0, "Zed", MuteType::ByName, 0), keying);
        store.update(a(), entry(0, "Abe", MuteType::ByName, 0), keying);
        assert_eq!(
            rows(&store, a()),
            vec![
                (0, "Abe".to_owned(), 0),
                (0, "Zed".to_owned(), 0),
                (9, "b user ".to_owned(), 14),
                (9, "Other Name".to_owned(), 0),
            ]
        );
        store.remove(a(), Uuid::from_u128(9), "Never The Name", keying);
        store.remove(a(), Uuid::from_u128(9), "B USER", keying);
        assert_eq!(
            rows(&store, a()),
            vec![
                (0, "Abe".to_owned(), 0),
                (0, "Zed".to_owned(), 0),
                (9, "Other Name".to_owned(), 0),
            ]
        );
    }

    #[test]
    fn a_list_belongs_to_its_avatar() {
        let mut store = MuteStore::default();
        let b = AgentKey::from(Uuid::from_u128(0xB));
        store.update(
            a(),
            entry(9, "Some One", MuteType::Agent, 0),
            MuteKeying::ById,
        );
        assert_eq!(rows(&store, b), vec![]);
        assert_eq!(rows(&store, a()).len(), 1);
    }
}
