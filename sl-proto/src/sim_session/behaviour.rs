//! Which grid this simulator answers like, where the grids answer differently.
//!
//! Second Life and OpenSim disagree in a handful of places this session
//! models as knobs rather than behaviours — the LLSD types of a parcel's
//! properties, the shape of an inventory fetch, whether a logout is answered,
//! what an object update states of its owner, and the rest below. Ten of
//! [`SimSession`](super::SimSession)'s fields were those knobs, interleaved
//! with the circuit state; they are [`GridBehaviour`] now.
//!
//! A driver sets them once, before the session serves anything, through the
//! session's own `set_*` methods (each documents the grids it tells apart),
//! and the handlers only read them. Every default is Second Life's, the
//! stricter of the two answers wherever they differ.

use crate::link::BodyCoding;
use crate::sim_caps::LlsdLabel;
use crate::{InventoryDialect, ParcelLlsdDialect};

/// What a read of a parcel's environment answers with
/// ([`SimSession::set_serves_parcel_environments`](super::SimSession::set_serves_parcel_environments)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ParcelEnvironments {
    /// The parcel's own environment, where one is stored.
    Served,
    /// `is_default` for every parcel, whatever is stored.
    Inherited,
}

/// Whether a `RegionExperiences` POST is applied
/// ([`SimSession::set_region_experiences_writable`](super::SimSession::set_region_experiences_writable)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RegionExperiencesWrites {
    /// Applied, and the lists now in force answered.
    Applied,
    /// Refused `405 Method Not Allowed`, as Second Life refuses a resident.
    Refused,
}

/// What a simulator states of an object's owner in its updates
/// ([`SimSession::set_update_owner`](super::SimSession::set_update_owner),
/// [`SimSession::set_owner_modify_to_others`](super::SimSession::set_owner_modify_to_others)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct UpdateOwnership {
    /// Which owner an update states.
    pub(super) owner: super::UpdateOwner,
    /// Whether a viewer that does not own an object is told its owner may
    /// modify it.
    pub(super) owner_modify_to_others: bool,
}

/// The answers this simulator gives where the two live grids differ.
#[derive(Debug)]
pub(super) struct GridBehaviour {
    /// Whether an **update** capability's completion names the item it wrote;
    /// see [`SimSession::set_update_completion_names_item`](super::SimSession::set_update_completion_names_item).
    pub(super) update_completion_names_item: bool,
    /// Which grid's wire types the event-queue `ParcelProperties` uses; see
    /// [`SimSession::set_parcel_dialect`](super::SimSession::set_parcel_dialect).
    pub(super) parcel_dialect: ParcelLlsdDialect,
    /// Which grid's inventory answers this session gives; see
    /// [`SimSession::set_inventory_dialect`](super::SimSession::set_inventory_dialect).
    pub(super) inventory_dialect: InventoryDialect,
    /// Whether an `ExtEnvironment` PUT or DELETE is answered with a bare
    /// verdict in place of the settings now in force; see
    /// [`SimSession::set_bare_environment_replies`](super::SimSession::set_bare_environment_replies).
    pub(super) bare_environment_replies: bool,
    /// Whether a parcel's own environment is served, or every parcel read
    /// answers `is_default`; see
    /// [`SimSession::set_serves_parcel_environments`](super::SimSession::set_serves_parcel_environments).
    pub(super) parcel_environments: ParcelEnvironments,
    /// Whether a `RegionExperiences` POST is applied; see
    /// [`SimSession::set_region_experiences_writable`](super::SimSession::set_region_experiences_writable).
    pub(super) region_experiences_writes: RegionExperiencesWrites,
    /// Whether a `LogoutRequest` closes the session without its `LogoutReply`;
    /// see [`SimSession::set_withholds_logout_reply`](super::SimSession::set_withholds_logout_reply).
    pub(super) withholds_logout_reply: bool,
    /// What a root agent is told when its circuit times out; see
    /// [`SimSession::set_timeout_kick`](super::SimSession::set_timeout_kick).
    pub(super) timeout_kick: Option<String>,
    /// How an `ObjectUpdate` body is put on the wire; see
    /// [`SimSession::set_short_zero_tails`](super::SimSession::set_short_zero_tails).
    pub(super) object_update_coding: BodyCoding,
    /// What an `ObjectUpdate` states of an object's owner; see
    /// [`SimSession::set_update_owner`](super::SimSession::set_update_owner) and
    /// [`SimSession::set_owner_modify_to_others`](super::SimSession::set_owner_modify_to_others).
    pub(super) ownership: UpdateOwnership,
    /// How the `AttachmentResources` answer is labelled; see
    /// [`SimSession::set_attachment_resources_label`](super::SimSession::set_attachment_resources_label).
    pub(super) attachment_resources_label: LlsdLabel,
}

impl Default for GridBehaviour {
    /// Second Life's answer to every question.
    fn default() -> Self {
        Self {
            update_completion_names_item: false,
            parcel_dialect: ParcelLlsdDialect::SecondLife,
            inventory_dialect: InventoryDialect::SecondLife,
            bare_environment_replies: false,
            parcel_environments: ParcelEnvironments::Served,
            region_experiences_writes: RegionExperiencesWrites::Applied,
            withholds_logout_reply: false,
            timeout_kick: None,
            object_update_coding: BodyCoding::Plain,
            ownership: UpdateOwnership::default(),
            attachment_resources_label: LlsdLabel::Llsd,
        }
    }
}
