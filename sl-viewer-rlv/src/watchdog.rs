//! The viewer's **re-attach watchdog**: what makes an attachment lock stick.
//!
//! A lock is a rule the simulator does not know. Anything can still take a
//! locked attachment off — a detach from another viewer, a script's
//! `llDetachFromAvatar`, a replace landing on its point — and anything can
//! still put something on a point `@addattach=n` closed. `sl-rlv`'s
//! [`RlvAttachmentWatchdog`] decides what to undo; this module feeds it what
//! the viewer sees and sends what it decides:
//!
//! - every wear the viewer sends (`RezAttachment`, from any path, forced or
//!   not), so it knows what an add-locked point held before;
//! - every attachment that appears on or disappears from the agent, found by
//!   comparing what is worn frame to frame;
//! - the simulator's word that it saved what came off back into its item
//!   (`SaveAssetIntoInventory`, which Second Life sends), whereupon it goes
//!   straight back on;
//! - a tick every [`TICK_INTERVAL_SECONDS`] while anything is owed, which puts
//!   back what came off once the simulator has had time to save it, where no
//!   such word comes (OpenSim), and retries a wear that did not land.
//!
//! Reference (Firestorm, read-only): `RlvAttachmentLockWatchdog`
//! (`rlvlocks.cpp:492`).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, AttachmentMode, Command, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_rlv::{
    RlvAttachRequest, RlvAttachmentWatchdog, RlvOutfit, RlvOutfitChange, RlvWatchdogAction,
    RlvWearAction, RlvWornAttachment, RlvWornInventory, TICK_INTERVAL_SECONDS,
};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::rlv::{
    RlvSession, SETTING_WEAR_REPLACE_UNLOCKED, rlv_flag, rlv_shared_settings,
};
use sl_viewer_world_api::rlv_inventory::{RlvInventoryMirror, RlvOutfitRequest, own_outfit};
use sl_viewer_world_api::{AvatarState, ObjectState};
use uuid::Uuid;

/// The watchdog and what it compares against.
#[derive(Resource, Debug, Default)]
pub struct RlvWatchdog {
    /// The decision machine.
    dog: RlvAttachmentWatchdog,
    /// The attachments worn as of the last look, `None` before the first.
    worn: Option<Vec<RlvWornAttachment>>,
    /// The outfit as of the last look, for the locks of what came off.
    outfit: RlvOutfit,
    /// When the last tick ran, on the session clock.
    last_tick: f64,
}

/// The attachments `outfit` holds, in a fixed order.
fn attachments_of(outfit: &RlvOutfit) -> Vec<RlvWornAttachment> {
    let mut worn: Vec<RlvWornAttachment> = outfit.attachments().cloned().collect();
    worn.sort_by_key(|attachment| attachment.root);
    worn
}

/// What changed between two looks at the worn attachments: what came off, and
/// what came on.
///
/// An attachment already worn whose item or point became known since counts
/// as come on: Second Life streams a worn object before the update that names
/// its item (`AttachItemID`), and the watchdog can only match an arrival it
/// knows the item of — a re-attach it is waiting for would otherwise never
/// be ticked off and go out again every half minute.
fn changes(
    before: &[RlvWornAttachment],
    after: &[RlvWornAttachment],
) -> (Vec<RlvWornAttachment>, Vec<RlvWornAttachment>) {
    let gone = before
        .iter()
        .filter(|was| !after.iter().any(|now| now.root == was.root))
        .cloned()
        .collect();
    let came = after
        .iter()
        .filter(|now| {
            !before
                .iter()
                .any(|was| was.root == now.root && was.item == now.item && was.point == now.point)
        })
        .cloned()
        .collect();
    (gone, came)
}

/// Whether the watchdog is fed what came off and on: while anything restricts,
/// and while it still owes a re-attach. The collar that came off has its
/// restrictions collected long before it is put back, and an arrival it never
/// hears of would be retried for ever.
fn is_fed(state: &sl_rlv::RlvState, dog: &RlvAttachmentWatchdog) -> bool {
    state.restricting_objects().next().is_some() || !dog.is_idle()
}

/// Tell the watchdog about every wear the viewer sent this frame.
pub(crate) fn note_rlv_wear_requests(
    mut sent: MessageReader<SlCommand>,
    session: Res<RlvSession>,
    inventory: Option<Res<RlvInventoryMirror>>,
    settings: Option<Res<ViewerSettings>>,
    time: Res<Time>,
    mut watchdog: ResMut<RlvWatchdog>,
) {
    let wears: Vec<(Uuid, RlvWearAction)> = sent
        .read()
        .flat_map(|command| match &command.0 {
            Command::RezAttachment(rez) => vec![rez],
            Command::RezAttachments { attachments, .. } => attachments.iter().collect(),
            _ => Vec::new(),
        })
        .map(|rez| {
            let action = match rez.mode {
                AttachmentMode::Add => RlvWearAction::Add,
                AttachmentMode::Replace => RlvWearAction::Replace,
            };
            (rez.item_id.uuid(), action)
        })
        .collect();
    if wears.is_empty() || session.state().restricting_objects().next().is_none() {
        return;
    }
    let empty = RlvInventoryMirror::default();
    let inventory = inventory.as_deref().unwrap_or(&empty);
    let shared = rlv_shared_settings(settings.as_deref());
    let locks = session.state().locks();
    let now = time.elapsed_secs_f64();
    let watchdog = &mut *watchdog;
    let source = RlvWornInventory::new(inventory, &watchdog.outfit, &shared);
    for (item, action) in wears {
        watchdog
            .dog
            .on_wear_requested(item, action, now, &locks, &source);
    }
}

/// The mirrors what the agent wears is read from.
#[derive(SystemParam)]
pub(crate) struct WornMirrors<'w> {
    /// Who the agent is.
    identity: Option<Res<'w, SlIdentity>>,
    /// The inventory.
    inventory: Option<Res<'w, RlvInventoryMirror>>,
    /// The objects.
    objects: Option<Res<'w, ObjectState>>,
    /// The avatars.
    avatars: Option<Res<'w, AvatarState>>,
}

/// Compare what is worn with the last look, tell the watchdog what came and
/// went, tick it while it owes anything, and send what it decides.
#[expect(
    clippy::too_many_arguments,
    reason = "the mirrors it compares, the saves it hears of and the two places its answers go"
)]
pub(crate) fn run_rlv_watchdog(
    session: Res<RlvSession>,
    mirrors: WornMirrors,
    mut events: MessageReader<SlEvent>,
    settings: Option<Res<ViewerSettings>>,
    time: Res<Time>,
    mut watchdog: ResMut<RlvWatchdog>,
    mut commands: MessageWriter<SlCommand>,
    mut outfit_requests: MessageWriter<RlvOutfitRequest>,
) {
    // Read every frame, so a save heard before the agent is known is not
    // kept to be read later.
    let saved: Vec<Uuid> = events
        .read()
        .filter_map(|event| match &event.0 {
            SlSessionEvent::AssetSavedIntoInventory { item_id, .. } => Some(item_id.uuid()),
            _ => None,
        })
        .collect();
    let (Some(agent), Some(inventory), Some(objects), Some(avatars)) = (
        mirrors
            .identity
            .as_deref()
            .and_then(|identity| identity.agent_id),
        mirrors.inventory.as_deref(),
        mirrors.objects.as_deref(),
        mirrors.avatars.as_deref(),
    ) else {
        return;
    };
    let watchdog = &mut *watchdog;
    watchdog
        .dog
        .set_wear_replace_unlocked(rlv_flag(settings.as_deref(), SETTING_WEAR_REPLACE_UNLOCKED));
    let outfit = own_outfit(inventory, objects, avatars, agent);
    let now_worn = attachments_of(&outfit);
    let now = time.elapsed_secs_f64();
    let mut actions = Vec::new();
    if let Some(before) = watchdog.worn.as_deref()
        && before != now_worn.as_slice()
        && is_fed(session.state(), &watchdog.dog)
    {
        let (gone, came) = changes(before, &now_worn);
        debug!("rlv: watchdog sees {gone:?} come off and {came:?} come on");
        let shared = rlv_shared_settings(settings.as_deref());
        let locks = session.state().locks();
        // What came off is looked up as it was worn: its folder, its point.
        let was = RlvWornInventory::new(inventory, &watchdog.outfit, &shared);
        for attachment in &gone {
            let outcome = watchdog.dog.on_detach(attachment, now, &locks, &was);
            if !outcome.allowed {
                info!(
                    "rlv: {:?} came off {:?} but is locked; it goes back on",
                    attachment.item, attachment.point
                );
            }
            actions.extend(outcome.actions);
        }
        let is = RlvWornInventory::new(inventory, &outfit, &shared);
        for attachment in &came {
            let outcome = watchdog.dog.on_attach(attachment, now, &locks, &is);
            if !outcome.allowed {
                info!(
                    "rlv: {:?} on {:?} is not allowed there; undoing it",
                    attachment.item, attachment.point
                );
            }
            actions.extend(outcome.actions);
        }
    }
    // What came off is put back as soon as the simulator has stored it, rather
    // than after the tick's wait (`onSavedAssetIntoInventory`).
    for item in saved {
        actions.extend(watchdog.dog.on_asset_saved(item, now));
    }
    if !watchdog.dog.is_idle() && now - watchdog.last_tick >= TICK_INTERVAL_SECONDS {
        watchdog.last_tick = now;
        actions.extend(watchdog.dog.tick(now, |item| inventory.is_present(item)));
    }
    watchdog.worn = Some(now_worn);
    watchdog.outfit = outfit;
    send_actions(actions, agent, objects, &mut commands, &mut outfit_requests);
}

/// Send what the watchdog decided.
fn send_actions(
    actions: Vec<RlvWatchdogAction>,
    agent: AgentKey,
    objects: &ObjectState,
    commands: &mut MessageWriter<SlCommand>,
    outfit_requests: &mut MessageWriter<RlvOutfitRequest>,
) {
    let mut change = RlvOutfitChange::default();
    for action in actions {
        match action {
            RlvWatchdogAction::Detach(roots) => {
                let local_ids = roots
                    .iter()
                    .flat_map(|root| objects.scoped_by_full_id(*root))
                    .collect::<Vec<_>>();
                if !local_ids.is_empty() {
                    commands.write(SlCommand(Command::DetachObjects { local_ids }));
                }
            }
            RlvWatchdogAction::Attach { item, point } => {
                change
                    .attach
                    .push(RlvAttachRequest::new(item, Some(point), true));
            }
            other => warn!("rlv: a watchdog action this viewer does not know: {other:?}"),
        }
    }
    if !change.is_empty() {
        info!(
            "rlv: the watchdog puts back {:?} on {agent:?}",
            change.attach
        );
        outfit_requests.write(RlvOutfitRequest(change));
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_rlv::{
        RlvAttachmentPoint, RlvAttachmentWatchdog, RlvOutfit, RlvState, RlvWornAttachment,
        RlvWornInventory,
    };
    use sl_viewer_world_api::rlv::rlv_shared_settings;
    use sl_viewer_world_api::rlv_inventory::RlvInventoryMirror;
    use uuid::Uuid;

    use super::{changes, is_fed};

    /// **The watchdog is fed while it owes a re-attach**, even once nothing
    /// restricts any more: the collar that came off has its restrictions
    /// collected long before it is put back, and its arrival must still be
    /// seen, or the re-attach is retried for ever.
    #[test]
    fn a_reattach_owed_keeps_the_watchdog_fed() -> Result<(), TestError> {
        let collar = Uuid::from_u128(0xc0);
        let chest = RlvAttachmentPoint::from_name("chest").ok_or("no chest")?;
        let mut state = RlvState::new();
        let mut dog = RlvAttachmentWatchdog::new();
        assert!(!is_fed(&state, &dog), "nothing restricts, nothing is owed");

        for command in sl_rlv::parse_chat_line("@remattach:chest=n").ok_or("not a line")? {
            let _applied = state.apply(collar, &command.map_err(|error| error.to_string())?);
        }
        assert!(is_fed(&state, &dog), "a restriction is held");

        let worn = RlvWornAttachment::new(collar, chest, Some(Uuid::from_u128(0xc1)));
        let inventory = RlvInventoryMirror::default();
        let outfit = RlvOutfit::new();
        let shared = rlv_shared_settings(None);
        let source = RlvWornInventory::new(&inventory, &outfit, &shared);
        let outcome = dog.on_detach(&worn, 100.0, &state.locks(), &source);
        assert!(!outcome.allowed, "the lock holds it");

        // The collar is gone, so what it held is collected: nothing restricts.
        state.clear_object(collar);
        assert!(state.restricting_objects().next().is_none());
        assert!(
            is_fed(&state, &dog),
            "the re-attach is still owed, so its arrival must be seen"
        );
        Ok(())
    }

    /// A boxed error so tests can use `?`.
    type TestError = Box<dyn core::error::Error>;

    #[test]
    fn changes_are_what_came_off_and_what_came_on() -> Result<(), TestError> {
        let neck = RlvAttachmentPoint::from_name("neck").ok_or("no neck")?;
        let collar = RlvWornAttachment::new(Uuid::from_u128(1), neck, Some(Uuid::from_u128(11)));
        let bell = RlvWornAttachment::new(Uuid::from_u128(2), neck, Some(Uuid::from_u128(12)));
        let (gone, came) = changes(core::slice::from_ref(&collar), core::slice::from_ref(&bell));
        assert_eq!(gone, vec![collar.clone()]);
        assert_eq!(came, vec![bell]);
        let both = core::slice::from_ref(&collar);
        let (gone, came) = changes(both, both);
        assert!(gone.is_empty() && came.is_empty());
        Ok(())
    }

    #[test]
    fn an_attachment_whose_item_arrives_late_comes_on_then() -> Result<(), TestError> {
        let neck = RlvAttachmentPoint::from_name("neck").ok_or("no neck")?;
        let nameless = RlvWornAttachment::new(Uuid::from_u128(1), neck, None);
        let named = RlvWornAttachment::new(Uuid::from_u128(1), neck, Some(Uuid::from_u128(11)));
        let (gone, came) = changes(
            core::slice::from_ref(&nameless),
            core::slice::from_ref(&named),
        );
        assert!(gone.is_empty(), "the object never left: {gone:?}");
        assert_eq!(came, vec![named]);
        Ok(())
    }
}
