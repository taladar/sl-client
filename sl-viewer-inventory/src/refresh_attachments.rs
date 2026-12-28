//! **Refresh Attachments**: Avatar Health's Alt+Shift+R, the reference's
//! `LLAttachmentsMgr::refreshAttachments`.
//!
//! Every attachment our avatar wears from inventory is asked for again, on
//! the point it is on and **added** there (`ATTACHMENT_ADD`), so nothing
//! already worn is knocked off. A simulator that lost track of an attachment
//! sends it again; one that has it changes nothing. As in the reference:
//!
//! - a **temporary** attachment, which names no inventory item, is left out;
//! - an item asked for in the last [`MIN_RETRY_REQUEST_SECS`] seconds — by
//!   this or by anything else that attaches — is not asked for again;
//! - the requests go out **one per frame** (`requestAttachments`, FIRE-6070:
//!   a burst of them loses some on a busy region), each a
//!   `RezMultipleAttachmentsFromInv` of one item that detaches nothing first.

use std::collections::{HashMap, VecDeque};

use bevy::prelude::*;
use sl_client_bevy::{
    AttachmentMode, AttachmentPoint, Command, DetachOrder, InventoryKey, RezAttachment, SlCommand,
    SlIdentity, TransactionId, Uuid,
};

use crate::inventory::InventoryModel;
use crate::world_api::{AvatarState, ObjectState};

/// How long after an item was asked for it is not asked for again, in seconds
/// (the reference's `MIN_RETRY_REQUEST_TIME`).
pub const MIN_RETRY_REQUEST_SECS: f32 = 5.0;

/// Ask for every worn attachment again (the menu item and its accelerator).
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefreshAttachments;

/// The refresh's bookkeeping: the requests still to send, and when each item
/// was last asked for.
#[derive(Resource, Debug, Default)]
pub(crate) struct AttachmentRefresh {
    /// The requests still to send, one a frame.
    queue: VecDeque<RezAttachment>,
    /// When (`Time::elapsed_secs`) each item was last asked for.
    requested: HashMap<InventoryKey, f32>,
}

impl AttachmentRefresh {
    /// Whether `item` was asked for within the retry window before `now`.
    fn recently_requested(&self, item: InventoryKey, now: f32) -> bool {
        self.requested
            .get(&item)
            .is_some_and(|&at| now - at < MIN_RETRY_REQUEST_SECS)
    }

    /// Queue a request for each of `worn` (item, point, name, description)
    /// that is neither queued nor recently asked for.
    fn queue_worn(&mut self, worn: Vec<RezAttachment>, now: f32) -> usize {
        let mut queued = 0_usize;
        for attachment in worn {
            if self.recently_requested(attachment.item_id, now)
                || self
                    .queue
                    .iter()
                    .any(|pending| pending.item_id == attachment.item_id)
            {
                continue;
            }
            self.queue.push_back(attachment);
            queued = queued.saturating_add(1);
        }
        queued
    }
}

/// The reads a refresh needs, bundled as one system parameter.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct WornAttachmentFacts<'w> {
    /// The scene's objects, which hold the attachments.
    objects: Res<'w, ObjectState>,
    /// The avatars, which say whose avatar an attachment hangs off.
    avatars: Res<'w, AvatarState>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The inventory, for each item's name and description.
    model: Res<'w, InventoryModel>,
}

impl WornAttachmentFacts<'_> {
    /// A request, adding it again on its point, for every attachment our
    /// avatar wears from inventory.
    fn worn_requests(&self) -> Vec<RezAttachment> {
        let Some(agent) = self.identity.agent_id else {
            return Vec::new();
        };
        let mut requests: Vec<RezAttachment> = self
            .objects
            .inventory_attachments_worn_by(&self.avatars, agent)
            .filter_map(|(item, _avatar)| {
                let (_scoped, tracked) =
                    self.objects
                        .worn_attachment_of_item(&self.avatars, agent, item)?;
                let point = AttachmentPoint::from_code(tracked.attachment_point?);
                let key = InventoryKey::from(item);
                let info = self.model.find_item(key);
                Some(RezAttachment {
                    item_id: key,
                    owner_id: agent.uuid(),
                    attachment_point: point,
                    mode: AttachmentMode::Add,
                    name: info.map(|info| info.name.clone()).unwrap_or_default(),
                    description: info
                        .map(|info| info.description.clone())
                        .unwrap_or_default(),
                })
            })
            .collect();
        requests.sort_by_key(|request| request.item_id);
        requests.dedup_by_key(|request| request.item_id);
        requests
    }
}

/// Note every attach request sent this frame, from anywhere, so a refresh does
/// not ask again for what was just asked for.
pub(crate) fn note_attach_requests(
    time: Res<Time>,
    mut commands: MessageReader<SlCommand>,
    mut refresh: ResMut<AttachmentRefresh>,
) {
    let now = time.elapsed_secs();
    for SlCommand(command) in commands.read() {
        match command {
            Command::RezAttachment(attachment) => {
                let _previous = refresh.requested.insert(attachment.item_id, now);
            }
            Command::RezAttachments { attachments, .. } => {
                for attachment in attachments {
                    let _previous = refresh.requested.insert(attachment.item_id, now);
                }
            }
            _other => {}
        }
    }
}

/// Queue this frame's refreshes and send the next queued request.
pub(crate) fn refresh_attachments(
    time: Res<Time>,
    mut requests: MessageReader<RefreshAttachments>,
    facts: WornAttachmentFacts,
    mut refresh: ResMut<AttachmentRefresh>,
    mut commands: MessageWriter<SlCommand>,
) {
    let now = time.elapsed_secs();
    if requests.read().count() > 0 {
        let queued = refresh.queue_worn(facts.worn_requests(), now);
        info!("refreshing {queued} attachment(s)");
    }
    if let Some(attachment) = refresh.queue.pop_front() {
        commands.write(SlCommand(Command::RezAttachments {
            compound_id: TransactionId::from(Uuid::new_v4()),
            detach: DetachOrder::Keep,
            attachments: vec![attachment],
        }));
    }
}

/// The plugin for Refresh Attachments.
#[derive(Debug, Default, Clone, Copy)]
pub struct RefreshAttachmentsPlugin;

impl Plugin for RefreshAttachmentsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AttachmentRefresh>()
            .add_message::<RefreshAttachments>()
            .add_message::<SlCommand>()
            .add_systems(Update, (refresh_attachments, note_attach_requests).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::{AttachmentRefresh, MIN_RETRY_REQUEST_SECS};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AttachmentMode, AttachmentPoint, InventoryKey, RezAttachment, Uuid};

    /// A request to add `item` on the chest.
    fn request(item: u128) -> RezAttachment {
        RezAttachment {
            item_id: InventoryKey::from(Uuid::from_u128(item)),
            owner_id: Uuid::from_u128(0x0a),
            attachment_point: AttachmentPoint::Chest,
            mode: AttachmentMode::Add,
            name: String::new(),
            description: String::new(),
        }
    }

    /// An item asked for within the retry window, or already queued, is left
    /// out; one asked for longer ago is asked for again.
    #[test]
    fn recent_and_queued_items_are_not_asked_for_again() {
        let mut refresh = AttachmentRefresh::default();
        let _previous = refresh
            .requested
            .insert(InventoryKey::from(Uuid::from_u128(1)), 10.0);
        let _old = refresh
            .requested
            .insert(InventoryKey::from(Uuid::from_u128(2)), 0.0);
        let now = MIN_RETRY_REQUEST_SECS + 1.0;
        assert_eq!(
            refresh.queue_worn(vec![request(1), request(2), request(3)], now),
            2
        );
        assert_eq!(refresh.queue_worn(vec![request(3)], now), 0);
        let queued: Vec<Uuid> = refresh
            .queue
            .iter()
            .map(|pending| pending.item_id.uuid())
            .collect();
        assert_eq!(queued, vec![Uuid::from_u128(2), Uuid::from_u128(3)]);
    }
}
