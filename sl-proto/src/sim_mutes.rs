//! The simulator side of the mute (block) list: the three requests a
//! [`SimSession`] decodes into typed [`ServerEvent`]s, and the three answers to
//! a read, each the inverse of the client's handling of the same message.
//!
//! A read (`MuteListRequest`) names the CRC-32 of the copy the viewer has
//! cached. Both grids answer an empty list with the `emptymutelist`
//! `GenericMessage`, a list matching the cached copy with `UseCachedMuteList`,
//! and any other list with a `MuteListUpdate` naming a file the viewer then
//! fetches over `Xfer` (`mute-list`, 2026-10-16; `book/src/gridspec/friends.md`
//! § Mute list). The file itself is [`mute_list_file`](crate::mute_list_file).
//! An edit (`UpdateMuteListEntry`, `RemoveMuteListEntry`) is never answered.
//!
//! Like the rest of [`SimSession`], nothing here keeps the list: what an edit
//! does to it, which differs between the grids, is the driver's.

use std::time::Instant;

use sl_wire::messages::{
    AnyMessage, GenericMessage, GenericMessageAgentDataBlock, GenericMessageMethodDataBlock,
    GenericMessageParamListBlock, MuteListUpdate, MuteListUpdateMuteDataBlock, UseCachedMuteList,
    UseCachedMuteListAgentDataBlock,
};
use uuid::Uuid;

use crate::sim_session::{trimmed_string, with_nul};
use crate::types::{MuteEntry, MuteFlags, MuteType, Reliability};
use crate::{Error, ServerEvent, SimSession};

/// The generic method that says the mute list is empty.
const EMPTY_MUTE_LIST: &str = "emptymutelist";

/// The typed event a mute-list request or edit stands for, or `None` for any
/// other message (which the session dispatches as usual).
pub(crate) fn mute_server_event(message: &AnyMessage) -> Option<ServerEvent> {
    let event = match message {
        AnyMessage::MuteListRequest(request) => ServerEvent::RequestMuteList {
            cached_crc: request.mute_data.mute_crc,
        },
        AnyMessage::UpdateMuteListEntry(update) => {
            let data = &update.mute_data;
            ServerEvent::UpdateMuteListEntry(MuteEntry {
                id: data.mute_id,
                name: trimmed_string(&data.mute_name),
                mute_type: MuteType::from_i32(data.mute_type),
                flags: MuteFlags(data.mute_flags),
            })
        }
        AnyMessage::RemoveMuteListEntry(removal) => ServerEvent::RemoveMuteListEntry {
            id: removal.mute_data.mute_id,
            name: trimmed_string(&removal.mute_data.mute_name),
        },
        _other => return None,
    };
    Some(event)
}

#[expect(
    clippy::multiple_inherent_impl,
    reason = "the mute-list answers own their `impl SimSession` block, apart from the session's \
              canonical impl in `sim_session.rs`"
)]
impl SimSession {
    /// The agent the mute answers are addressed to (nil before the circuit
    /// names one).
    fn mute_agent_uuid(&self) -> Uuid {
        self.agent_id().map_or_else(Uuid::nil, |agent| agent.uuid())
    }

    /// Says the agent's mute list is empty — the `emptymutelist`
    /// `GenericMessage`, one empty parameter as OpenSim's `LLClientView`
    /// packs it — in answer to [`ServerEvent::RequestMuteList`] (the client's
    /// empty [`Event::MuteList`](crate::Event::MuteList)). Both grids answer an
    /// empty list so, whatever CRC the request named.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open.
    pub fn send_empty_mute_list(&mut self, now: Instant) -> Result<(), Error> {
        let message = AnyMessage::GenericMessage(GenericMessage {
            agent_data: GenericMessageAgentDataBlock {
                agent_id: self.mute_agent_uuid(),
                session_id: self.session_id().unwrap_or_else(Uuid::nil),
                transaction_id: Uuid::nil(),
            },
            method_data: GenericMessageMethodDataBlock {
                method: with_nul(EMPTY_MUTE_LIST),
                invoice: Uuid::nil(),
            },
            param_list: vec![GenericMessageParamListBlock {
                parameter: Vec::new(),
            }],
        });
        self.push(&message, Reliability::Reliable, now)
    }

    /// Says the client's cached copy of its mute list is current
    /// (`UseCachedMuteList`) — the answer to a
    /// [`ServerEvent::RequestMuteList`] naming the CRC of the list's file (the
    /// client's [`Event::MuteListUnchanged`](crate::Event::MuteListUnchanged)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open.
    pub fn send_use_cached_mute_list(&mut self, now: Instant) -> Result<(), Error> {
        let message = AnyMessage::UseCachedMuteList(UseCachedMuteList {
            agent_data: UseCachedMuteListAgentDataBlock {
                agent_id: self.mute_agent_uuid(),
            },
        });
        self.push(&message, Reliability::Reliable, now)
    }

    /// Offers the agent's mute list as the `Xfer` file `filename` and points
    /// the client at it (`MuteListUpdate`) — the answer to a
    /// [`ServerEvent::RequestMuteList`] for a list that is not empty and not
    /// the cached copy. The client fetches the file and reads it into an
    /// [`Event::MuteList`](crate::Event::MuteList).
    ///
    /// `file` is the list as [`mute_list_file`](crate::mute_list_file) writes
    /// it; it is registered with
    /// [`register_xfer_file`](Self::register_xfer_file), replacing an earlier
    /// copy under the same name.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if `filename` is longer than its field holds.
    pub fn send_mute_list_update(
        &mut self,
        filename: &str,
        file: Vec<u8>,
        now: Instant,
    ) -> Result<(), Error> {
        self.register_xfer_file(filename, file);
        let message = AnyMessage::MuteListUpdate(MuteListUpdate {
            mute_data: MuteListUpdateMuteDataBlock {
                agent_id: self.mute_agent_uuid(),
                filename: with_nul(filename),
            },
        });
        self.push(&message, Reliability::Reliable, now)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_wire::messages::{
        AnyMessage, MuteListRequest, MuteListRequestAgentDataBlock, MuteListRequestMuteDataBlock,
        RemoveMuteListEntry, RemoveMuteListEntryAgentDataBlock, RemoveMuteListEntryMuteDataBlock,
        UpdateMuteListEntry, UpdateMuteListEntryAgentDataBlock, UpdateMuteListEntryMuteDataBlock,
    };
    use uuid::Uuid;

    use super::mute_server_event;
    use crate::ServerEvent;
    use crate::types::{MuteEntry, MuteFlags, MuteType};

    #[test]
    fn a_read_carries_its_cached_crc() {
        let request = AnyMessage::MuteListRequest(MuteListRequest {
            agent_data: MuteListRequestAgentDataBlock {
                agent_id: Uuid::from_u128(1),
                session_id: Uuid::from_u128(2),
            },
            mute_data: MuteListRequestMuteDataBlock {
                mute_crc: 0xCBF4_3926,
            },
        });
        assert_eq!(
            mute_server_event(&request),
            Some(ServerEvent::RequestMuteList {
                cached_crc: 0xCBF4_3926
            })
        );
    }

    #[test]
    fn an_edit_carries_the_entry_and_a_removal_its_id_and_name() {
        let update = AnyMessage::UpdateMuteListEntry(UpdateMuteListEntry {
            agent_data: UpdateMuteListEntryAgentDataBlock {
                agent_id: Uuid::from_u128(1),
                session_id: Uuid::from_u128(2),
            },
            mute_data: UpdateMuteListEntryMuteDataBlock {
                mute_id: Uuid::from_u128(3),
                mute_name: b"Some One\0".to_vec(),
                mute_type: 1,
                mute_flags: 14,
            },
        });
        assert_eq!(
            mute_server_event(&update),
            Some(ServerEvent::UpdateMuteListEntry(MuteEntry {
                id: Uuid::from_u128(3),
                name: "Some One".to_owned(),
                mute_type: MuteType::Agent,
                flags: MuteFlags(14),
            }))
        );
        let removal = AnyMessage::RemoveMuteListEntry(RemoveMuteListEntry {
            agent_data: RemoveMuteListEntryAgentDataBlock {
                agent_id: Uuid::from_u128(1),
                session_id: Uuid::from_u128(2),
            },
            mute_data: RemoveMuteListEntryMuteDataBlock {
                mute_id: Uuid::nil(),
                mute_name: b"Spam\0".to_vec(),
            },
        });
        assert_eq!(
            mute_server_event(&removal),
            Some(ServerEvent::RemoveMuteListEntry {
                id: Uuid::nil(),
                name: "Spam".to_owned(),
            })
        );
    }
}
