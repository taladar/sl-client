//! Every file stream the simulator has in flight with its client, in one place.
//!
//! Five of [`SimSession`](super::SimSession)'s fields were the legacy transfer
//! registries — the files offered for download, the `Xfer` sends and pulls in
//! flight, the id counter that names a pull, and the asset `TransferRequest`s
//! parked for the driver. They are [`SimTransfers`] now, the server twin of the
//! client session's `Transfers`.
//!
//! The registries stay directly readable: the handlers that drive one stream
//! have nothing to say to the others. What the type owns is what is true of
//! *all* of them — the id allocation ([`SimTransfers::mint_xfer_id`]), the
//! earliest instant any of them needs a sweep ([`SimTransfers::next_deadline`]),
//! the sweeps themselves ([`SimTransfers::take_expired_xfers`],
//! [`SimTransfers::take_expired_serves`]) and what a closed circuit lets go of
//! ([`SimTransfers::release`]). Telling the client about an expiry is I/O, so
//! that stays on the session.

use crate::bookkeeping_ids::{TransactionId, TransferId, XferId};
use crate::link::merge_deadline;
use crate::types::AssetType;
use std::collections::BTreeMap;
use std::time::Instant;
use uuid::Uuid;

/// A `TransferRequest` parked for the driver to serve, with the deadline past
/// which the simulator answers it itself.
#[derive(Debug, Clone)]
pub(super) struct SimTransferServe {
    /// The raw request params, echoed back in the `TransferInfo`.
    pub(super) params: Vec<u8>,
    /// When the request is answered as unanswerable and dropped.
    pub(super) expires: Instant,
}

/// An outbound server-side `Xfer` file send in flight — the mirror of the
/// client's inbound [`Session::request_xfer`](crate::Session::request_xfer)
/// download. The registered file bytes are streamed one `SendXferPacket` at a
/// time, each released by the client's `ConfirmXferPacket` (the same
/// one-packet-in-flight pacing the client's own upload side uses).
#[derive(Debug)]
pub(super) struct SimXferSend {
    /// The filename the file was registered (and requested) under.
    pub(super) filename: String,
    /// The complete file bytes being streamed.
    pub(super) data: Vec<u8>,
    /// How many bytes of [`data`](Self::data) have already been sent.
    pub(super) sent: usize,
    /// The sequence number of the next `SendXferPacket` (the first is 0).
    pub(super) next_sequence: u32,
    /// Whether the final packet (high-bit end-of-file marker) has been sent
    /// and is only awaiting its confirmation.
    pub(super) last_sent: bool,
    /// When the send is abandoned for lack of a confirmation.
    pub(super) expires: Instant,
}

/// What an inbound server-side `Xfer` pull becomes once its final packet is
/// confirmed — the mirror of the client's download purpose tag.
#[derive(Debug)]
pub(super) enum SimXferReceivePurpose {
    /// The byte stream of an oversized legacy asset upload
    /// ([`Session::save_inventory_asset`](crate::Session::save_inventory_asset))
    /// the simulator requested from the client by its predicted `VFileID`;
    /// completes with an `AssetUploadComplete` and
    /// [`ServerEvent::AssetUploaded`](crate::ServerEvent::AssetUploaded).
    AssetUpload {
        /// The predicted stored asset id,
        /// `combine(transaction_id, secure_session_id)`.
        asset_id: Uuid,
        /// The asset type declared by the `AssetUploadRequest`.
        asset_type: AssetType,
        /// The upload's transaction id, echoed on
        /// [`ServerEvent::AssetUploaded`](crate::ServerEvent::AssetUploaded).
        transaction_id: TransactionId,
    },
    /// A named file the simulator pulled from the client
    /// ([`SimSession::request_xfer_upload`](super::SimSession::request_xfer_upload))
    /// — the terrain RAW upload; completes with
    /// [`ServerEvent::XferReceived`](crate::ServerEvent::XferReceived).
    NamedFile {
        /// The filename the pull named (the client's viewer-side name).
        filename: String,
        /// An alert sent as the last packet is taken, before it is confirmed
        /// ([`SimSession::request_xfer_upload_announced`](super::SimSession::request_xfer_upload_announced)).
        completion_alert: Option<String>,
    },
}

/// An inbound server-side `Xfer` pull in flight.
#[derive(Debug)]
pub(super) struct SimXferReceive {
    /// What the assembled bytes become.
    pub(super) purpose: SimXferReceivePurpose,
    /// The file bytes accumulated so far (the seq-0 length prefix stripped).
    pub(super) buffer: Vec<u8>,
    /// The packet number the next `SendXferPacket` must carry. `Xfer` is a
    /// strictly ordered, one-packet-in-flight stream, so anything else is a
    /// duplicate or a gap and is refused rather than concatenated blindly.
    pub(super) next_packet: u32,
    /// When the pull is abandoned for lack of a packet.
    pub(super) expires: Instant,
}

/// The simulator's in-flight file streams with one client: the files it
/// offers, the `Xfer` sends and pulls under way, and the asset transfers the
/// driver has yet to answer — plus the counter that names a pull.
#[derive(Debug)]
pub(super) struct SimTransfers {
    /// Files registered for the client to download over the legacy `Xfer`
    /// path, keyed by filename. An entry is consumed by the `RequestXfer`
    /// that starts its download (requests ask for delete-on-completion), so
    /// re-serving a name needs a fresh
    /// [`SimSession::register_xfer_file`](super::SimSession::register_xfer_file).
    pub(super) xfer_files: BTreeMap<String, Vec<u8>>,
    /// Outbound `Xfer` file sends in flight, keyed by the client-chosen id.
    pub(super) xfer_sends: BTreeMap<XferId, SimXferSend>,
    /// Inbound `Xfer` asset pulls in flight (oversized legacy uploads),
    /// keyed by the simulator-assigned id.
    pub(super) xfer_receives: BTreeMap<XferId, SimXferReceive>,
    /// The next simulator-assigned `Xfer` id for a pull (never zero); see
    /// [`mint_xfer_id`](Self::mint_xfer_id).
    next_xfer_id: XferId,
    /// Asset Transfer requests awaiting the driver's answer, keyed by the
    /// client-minted [`TransferId`] and holding the raw request params to echo
    /// back in the `TransferInfo` (as the reference serving side does) plus the
    /// deadline past which the simulator answers the request itself.
    pub(super) transfer_serves: BTreeMap<TransferId, SimTransferServe>,
}

impl Default for SimTransfers {
    fn default() -> Self {
        Self {
            xfer_files: BTreeMap::new(),
            xfer_sends: BTreeMap::new(),
            xfer_receives: BTreeMap::new(),
            next_xfer_id: XferId(1),
            transfer_serves: BTreeMap::new(),
        }
    }
}

impl SimTransfers {
    /// A fresh simulator-assigned `Xfer` id for a pull. Never zero: the
    /// counter wraps past `u64::MAX` back to `1`, as zero is the id a
    /// `RequestXfer` never names.
    pub(super) const fn mint_xfer_id(&mut self) -> XferId {
        let id = self.next_xfer_id;
        self.next_xfer_id = XferId(match self.next_xfer_id.get().checked_add(1) {
            Some(next) => next,
            None => 1,
        });
        id
    }

    /// The earliest instant any stream needs sweeping: a parked transfer's
    /// serve deadline, or an `Xfer` in either direction going quiet.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        let mut earliest = self
            .transfer_serves
            .values()
            .map(|serve| serve.expires)
            .min();
        merge_deadline(
            &mut earliest,
            self.xfer_sends
                .values()
                .map(|send| send.expires)
                .chain(self.xfer_receives.values().map(|receive| receive.expires))
                .min(),
        );
        earliest
    }

    /// Removes every `Xfer`, in either direction, that has gone quiet by `now`
    /// and returns their ids — sends first, then pulls, each in id order.
    pub(super) fn take_expired_xfers(&mut self, now: Instant) -> Vec<XferId> {
        let expired: Vec<XferId> = self
            .xfer_sends
            .iter()
            .filter(|(_id, send)| now >= send.expires)
            .map(|(id, _send)| *id)
            .chain(
                self.xfer_receives
                    .iter()
                    .filter(|(_id, receive)| now >= receive.expires)
                    .map(|(id, _receive)| *id),
            )
            .collect();
        for xfer_id in &expired {
            let _send = self.xfer_sends.remove(xfer_id);
            let _receive = self.xfer_receives.remove(xfer_id);
        }
        expired
    }

    /// Removes every parked transfer whose serve deadline has passed by `now`,
    /// returning each with the params its refusal echoes, in id order.
    pub(super) fn take_expired_serves(&mut self, now: Instant) -> Vec<(TransferId, Vec<u8>)> {
        let expired: Vec<TransferId> = self
            .transfer_serves
            .iter()
            .filter(|(_id, serve)| now >= serve.expires)
            .map(|(id, _serve)| *id)
            .collect();
        expired
            .into_iter()
            .filter_map(|id| {
                self.transfer_serves
                    .remove(&id)
                    .map(|serve| (id, serve.params))
            })
            .collect()
    }

    /// Lets go of every stream — what a closed circuit does. The id counter is
    /// kept: nothing reuses a pull's id within one session.
    pub(super) fn release(&mut self) {
        self.xfer_files = BTreeMap::new();
        self.xfer_sends = BTreeMap::new();
        self.xfer_receives = BTreeMap::new();
        self.transfer_serves = BTreeMap::new();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SimTransferServe, SimTransfers, SimXferReceive, SimXferReceivePurpose, SimXferSend,
    };
    use crate::bookkeeping_ids::{TransferId, XferId};
    use pretty_assertions::assert_eq;
    use std::time::{Duration, Instant};

    /// A send of `filename` that expires at `expires`.
    fn send(filename: &str, expires: Instant) -> SimXferSend {
        SimXferSend {
            filename: filename.to_owned(),
            data: vec![1, 2, 3],
            sent: 0,
            next_sequence: 0,
            last_sent: false,
            expires,
        }
    }

    /// A named-file pull that expires at `expires`.
    fn receive(expires: Instant) -> SimXferReceive {
        SimXferReceive {
            purpose: SimXferReceivePurpose::NamedFile {
                filename: "terrain.raw".to_owned(),
                completion_alert: None,
            },
            buffer: Vec::new(),
            next_packet: 0,
            expires,
        }
    }

    #[test]
    fn minted_xfer_ids_count_up_from_one_and_skip_zero_on_wrap() {
        let mut transfers = SimTransfers::default();
        assert_eq!(transfers.mint_xfer_id(), XferId(1));
        assert_eq!(transfers.mint_xfer_id(), XferId(2));
        transfers.next_xfer_id = XferId(u64::MAX);
        assert_eq!(transfers.mint_xfer_id(), XferId(u64::MAX));
        assert_eq!(transfers.mint_xfer_id(), XferId(1));
    }

    #[test]
    fn next_deadline_is_the_earliest_over_every_registry() {
        let now = Instant::now();
        let mut transfers = SimTransfers::default();
        assert_eq!(transfers.next_deadline(), None);
        let _send = transfers
            .xfer_sends
            .insert(XferId(5), send("a", now + Duration::from_secs(30)));
        let _serve = transfers.transfer_serves.insert(
            TransferId(uuid::Uuid::from_u128(1)),
            SimTransferServe {
                params: Vec::new(),
                expires: now + Duration::from_secs(20),
            },
        );
        assert_eq!(
            transfers.next_deadline(),
            Some(now + Duration::from_secs(20))
        );
        let _receive = transfers
            .xfer_receives
            .insert(XferId(6), receive(now + Duration::from_secs(10)));
        assert_eq!(
            transfers.next_deadline(),
            Some(now + Duration::from_secs(10))
        );
    }

    #[test]
    fn expired_xfers_leave_both_registries_and_live_ones_stay() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut transfers = SimTransfers::default();
        let _a = transfers.xfer_sends.insert(XferId(3), send("old", now));
        let _b = transfers.xfer_sends.insert(XferId(4), send("live", later));
        let _c = transfers.xfer_receives.insert(XferId(1), receive(now));
        let _d = transfers.xfer_receives.insert(XferId(2), receive(later));
        assert_eq!(
            transfers.take_expired_xfers(now),
            vec![XferId(3), XferId(1)]
        );
        assert_eq!(
            transfers.xfer_sends.keys().copied().collect::<Vec<_>>(),
            vec![XferId(4)]
        );
        assert_eq!(
            transfers.xfer_receives.keys().copied().collect::<Vec<_>>(),
            vec![XferId(2)]
        );
        assert_eq!(transfers.take_expired_xfers(now), Vec::new());
    }

    #[test]
    fn expired_serves_hand_back_their_params() {
        let now = Instant::now();
        let mut transfers = SimTransfers::default();
        let stale = TransferId(uuid::Uuid::from_u128(7));
        let live = TransferId(uuid::Uuid::from_u128(8));
        let _a = transfers.transfer_serves.insert(
            stale,
            SimTransferServe {
                params: vec![9, 9],
                expires: now,
            },
        );
        let _b = transfers.transfer_serves.insert(
            live,
            SimTransferServe {
                params: Vec::new(),
                expires: now + Duration::from_secs(1),
            },
        );
        assert_eq!(
            transfers.take_expired_serves(now),
            vec![(stale, vec![9, 9])]
        );
        assert!(transfers.transfer_serves.contains_key(&live));
    }

    #[test]
    fn release_drops_every_stream_but_keeps_the_id_counter() {
        let now = Instant::now();
        let mut transfers = SimTransfers::default();
        let _first = transfers.mint_xfer_id();
        let _file = transfers.xfer_files.insert("f".to_owned(), vec![1]);
        let _send = transfers.xfer_sends.insert(XferId(9), send("f", now));
        let _receive = transfers.xfer_receives.insert(XferId(1), receive(now));
        transfers.release();
        assert!(transfers.xfer_files.is_empty());
        assert!(transfers.xfer_sends.is_empty());
        assert!(transfers.xfer_receives.is_empty());
        assert_eq!(transfers.next_deadline(), None);
        assert_eq!(transfers.mint_xfer_id(), XferId(2));
    }
}
