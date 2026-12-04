//! The two-step uploads the simulator holds between their two requests.
//!
//! Every two-step capability — the `Update*` / `NewFile*` asset family, a
//! thumbnail or postcard, an abuse report with a screenshot — answers its
//! first request by parking what it said and minting an uploader for the
//! bytes, and completes when the bytes arrive. Those parked halves were four
//! of [`SimSession`](super::SimSession)'s fields, beside the uploader's own
//! state; they are [`ParkedUploads`] now.
//!
//! What the type owns is the parking discipline: one entry per ticket,
//! consumed by the second step, and all of them let go of together when the
//! circuit closes ([`ParkedUploads::release`]). Minting a ticket stays on the
//! session, which draws every id it hands out from one serial.

use super::CapsUploadMetadata;
use crate::sim_new_file::{Expected, SideUpload, UploaderState};
use sl_wire::AbuseReport;
use std::collections::BTreeMap;

/// The first halves of the two-step uploads in flight, and whether the
/// `NewFileAgentInventory` uploader still takes any.
#[derive(Debug, Default)]
pub(super) struct ParkedUploads {
    /// An abuse report parked by the first `SendUserReportWithScreenshot` step
    /// until the second step delivers the screenshot bytes.
    pending_report_screenshot: Option<Box<AbuseReport>>,
    /// Two-stage CAPS uploads parked between step 1 (the metadata POST, which
    /// mints the uploader URL) and step 2 (the raw-bytes POST that completes
    /// them), keyed by capability name and ticket.
    pending_caps_uploads: BTreeMap<(&'static str, u128), CapsUploadMetadata>,
    /// The first requests of the two-step uploads that are not asset uploads
    /// (a thumbnail, a postcard), parked by ticket until the bytes arrive.
    pending_side_uploads: BTreeMap<u128, SideUpload>,
    /// What each parked `NewFileAgentInventory` upload said it would cost and
    /// what its first answer quoted, by ticket — what the bytes are held to
    /// on a grid that holds them to anything.
    upload_expectations: BTreeMap<u128, (Expected, i32)>,
    /// Whether the `NewFileAgentInventory` uploader is stuck, as OpenSim's is
    /// after an object that is no mesh model. Outlives
    /// [`release`](Self::release): it is the uploader's state, not a parked
    /// request.
    uploader: UploaderState,
}

impl ParkedUploads {
    /// Parks the report from a first `SendUserReportWithScreenshot` step; a
    /// re-POST replaces the one parked before.
    pub(super) fn park_screenshot_report(&mut self, report: AbuseReport) {
        self.pending_report_screenshot = Some(Box::new(report));
    }

    /// Takes the parked screenshot-bearing report, if there is one.
    pub(super) const fn take_screenshot_report(&mut self) -> Option<Box<AbuseReport>> {
        self.pending_report_screenshot.take()
    }

    /// Parks a CAPS upload's step-1 metadata under its capability and
    /// `ticket`.
    pub(super) fn park_caps(
        &mut self,
        cap: &'static str,
        ticket: u128,
        metadata: CapsUploadMetadata,
    ) {
        let _previous = self.pending_caps_uploads.insert((cap, ticket), metadata);
    }

    /// Takes the step-1 metadata parked for `cap` under `ticket`.
    pub(super) fn take_caps(
        &mut self,
        cap: &'static str,
        ticket: u128,
    ) -> Option<CapsUploadMetadata> {
        self.pending_caps_uploads.remove(&(cap, ticket))
    }

    /// Parks a thumbnail or postcard upload's first request under `ticket`.
    pub(super) fn park_side(&mut self, ticket: u128, upload: SideUpload) {
        let _previous = self.pending_side_uploads.insert(ticket, upload);
    }

    /// Takes the side upload parked under `ticket`.
    pub(super) fn take_side(&mut self, ticket: u128) -> Option<SideUpload> {
        self.pending_side_uploads.remove(&ticket)
    }

    /// Notes what the upload parked under `ticket` said it would cost and
    /// what it was quoted.
    pub(super) fn note_expectation(&mut self, ticket: u128, expected: Expected, quoted: i32) {
        let _previous = self.upload_expectations.insert(ticket, (expected, quoted));
    }

    /// Takes what the upload parked under `ticket` said it would cost.
    pub(super) fn take_expectation(&mut self, ticket: u128) -> Option<(Expected, i32)> {
        self.upload_expectations.remove(&ticket)
    }

    /// Whether the `NewFileAgentInventory` uploader is stuck.
    pub(super) const fn uploader_stuck(&self) -> bool {
        matches!(self.uploader, UploaderState::Stuck)
    }

    /// Leaves the `NewFileAgentInventory` uploader stuck for the rest of the
    /// session.
    pub(super) const fn stick_uploader(&mut self) {
        self.uploader = UploaderState::Stuck;
    }

    /// Lets go of every parked request — what a closed circuit does. The
    /// uploader's state is not a request and stays as it is.
    pub(super) fn release(&mut self) {
        self.pending_report_screenshot = None;
        self.pending_caps_uploads = BTreeMap::new();
        self.upload_expectations = BTreeMap::new();
        self.pending_side_uploads = BTreeMap::new();
    }
}

#[cfg(test)]
mod tests {
    use super::ParkedUploads;
    use crate::sim_session::CapsUploadMetadata;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_parked_upload_is_taken_once_under_its_own_cap_and_ticket() {
        let mut uploads = ParkedUploads::default();
        uploads.park_caps("UploadBakedTexture", 1, CapsUploadMetadata::BakedTexture);
        uploads.park_caps("UploadBakedTexture", 2, CapsUploadMetadata::BakedTexture);
        assert_eq!(uploads.take_caps("UpdateNotecardAgentInventory", 1), None);
        assert_eq!(
            uploads.take_caps("UploadBakedTexture", 1),
            Some(CapsUploadMetadata::BakedTexture)
        );
        assert_eq!(uploads.take_caps("UploadBakedTexture", 1), None);
        assert_eq!(
            uploads.take_caps("UploadBakedTexture", 2),
            Some(CapsUploadMetadata::BakedTexture)
        );
    }

    #[test]
    fn release_drops_the_parked_requests_but_not_a_stuck_uploader() {
        let mut uploads = ParkedUploads::default();
        uploads.park_caps("UploadBakedTexture", 1, CapsUploadMetadata::BakedTexture);
        uploads.stick_uploader();
        uploads.release();
        assert_eq!(uploads.take_caps("UploadBakedTexture", 1), None);
        assert!(uploads.take_screenshot_report().is_none());
        assert!(uploads.uploader_stuck());
    }
}
