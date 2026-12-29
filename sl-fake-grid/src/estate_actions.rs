//! What an estate manager or a land's owner does **to another avatar**:
//! freezing, ejecting, sending home and kicking it
//! (`server-fake-grid-estate-actions`).
//!
//! The estate's records — its lists, its covenant, its messages — are answered
//! in [`crate::estate`], under the asking session's lock, because they are the
//! region's and nobody else's session is touched. These are not: each acts on
//! the avatar it names, which is a session of its own, so they are answered
//! here, one responder per session, after the asking session let its lock go
//! — the crate's lock rule is never to hold one session while locking
//! another.
//!
//! What each grid does was measured by the `estate` census (2026-10-17,
//! `book/src/gridspec/estate.md`), on OpenSim as its estate owner. Second
//! Life's side is what a resident without rights is told: its keyed alert for
//! a freeze or an eject ([`EstatePolicy::land_admin_refusals`]), and nothing
//! for the rest. What a manager's action does there is unmeasured, so the
//! Second-Life-flavoured grid does what OpenSim does.
//!
//! - **Freeze** (`FreezeUser`, OpenSim's `ClientOnParcelFreezeUser`): by
//!   whoever holds the land's powers over the parcel the target stands on — its
//!   owner, a member of the group owning it with `GP_LAND_ADMIN`, an estate
//!   manager — on anybody below a god's level. The target is told it is frozen
//!   for 30 seconds and its avatar stays where it stands; the freezer is told
//!   "Avatar Frozen."; 30 seconds later the target is told the freeze wore off.
//!   An unfreeze tells both, frozen or not.
//! - **Eject** (`EjectUser`, `ClientOnParcelEjectUser`): by the same, or an
//!   estate manager, on anybody but an estate manager or a god. The target is
//!   put at the nearest point off the parcel — the nearest other parcel, or the
//!   region's nearest edge where the parcel is the whole region — and both are
//!   told; with the ban, the target goes on the parcel's ban list.
//! - **Home** (`teleporthomeuser`, `teleporthomeallusers`, OpenSim's
//!   `EstateModule`): a teleport start "via location", then the home teleport;
//!   every avatar in the region for the second, the sender too, sent home twice
//!   — OpenSim's loop over the estate's regions sends each avatar of the
//!   asking region home twice per region, and the fake grid's estate is its one
//!   region. An avatar with no home is kicked.
//! - **A ban** (`estateaccessdelta`): the banned avatar, standing in the
//!   region, sent home, and kicked when it has none.
//! - **Kick** (`kickestate`): the target kicked off the grid.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sl_proto::{
    AgentKey, AlertInfo, EjectAction, EstateAccessDelta, EstateAccessKind, FreezeAction,
    ParcelAccessEntry, ParcelAccessScope, ServerEvent,
};
use sl_types::key::OwnerKey;
use sl_types::map::{RegionCoordinates, TeleportFlags};
use sl_types::parcel::ParcelAccessFlags;
use tokio::sync::broadcast;

use crate::driver::SharedSim;
use crate::imitates::{EstatePolicy, LandAdminRefusal};
use crate::runtime::GridCore;

/// How long a freeze lasts (`OnEndParcelFrozen`'s 30 000 ms timer).
const FREEZE: Duration = Duration::from_secs(30);

/// What the frozen avatar is told when the freeze wears off, as a non-modal
/// agent alert.
const FREEZE_WORN_OFF: &str = "/The freeze has worn off; you may go about your business.";

/// What the freezer is told.
const FROZEN: &str = "Avatar Frozen.";

/// What the unfreezer is told.
const UNFROZEN: &str = "Avatar Unfrozen.";

/// What the ejecter is told.
const EJECTED: &str = "Avatar Ejected.";

/// Second Life's refusal of a freeze from somebody without the land's
/// powers: its text and its key.
const FREEZE_REFUSED: (&str, &str) = (
    "Freeze failed because you don't have admin permission for that parcel.",
    "AvatarFreezeFailure",
);

/// Second Life's refusal of an eject from somebody without the land's
/// powers: its text and its key.
const EJECT_REFUSED: (&str, &str) = (
    "Eject failed because you don't have admin permission for that parcel.",
    "AvatarEjectFailed",
);

/// What an avatar an estate manager kicks is kicked with (`EstateModule`).
const KICKED_OUT: &str = "You have been kicked out";

/// What an avatar sent home with no home to go to is kicked with
/// (`EstateModule`, one avatar).
const HOME_FAILED: &str = "You were teleported home by the region owner, but the TP failed";

/// What an avatar of a send-everybody-home with no home to go to is kicked
/// with (`EstateModule`, every avatar).
const HOME_ALL_FAILED: &str =
    "You were teleported home by the region owner, but the TP failed - you have been logged out.";

/// What a banned avatar with no home to go to is kicked with
/// (`EstateManagementModule`).
const BANNED_HOME_FAILED: &str =
    "Your access to the region was revoked and TP home failed - you have been logged out.";

/// The user level from which an avatar is a god a freeze does not touch
/// (`GodController.UserLevel < 200`).
const GOD_LEVEL: u8 = 200;

/// The group power to eject and freeze on the group's land
/// (`GP_LAND_ADMIN`).
const POWER_LAND_ADMIN: u64 = 1 << 32;

/// How many times a send-everybody-home sends each avatar home: OpenSim's
/// loop takes the presence home once with its result ignored and once more
/// with its result read.
const HOME_ALL_TELEPORTS: usize = 2;

/// The number the next freeze is given, so that a freeze wearing off ends that
/// freeze and not a later one.
static FREEZES: AtomicU64 = AtomicU64::new(1);

/// The number of a new freeze, a god's ([`crate::god_tools`]) or the land's:
/// a later freeze's number tells a wearing-off timer it is no longer its own.
pub(crate) fn next_freeze() -> u64 {
    FREEZES.fetch_add(1, Ordering::Relaxed)
}

/// Answers the estate's and the land's actions on another avatar that the
/// session `shared` asks for, until it closes.
///
/// Boxed: activating a session spawns this responder, and the home teleport
/// it sends activates the destination's session — the explicit `dyn Future`
/// breaks the otherwise infinitely recursive future type, as
/// [`crate::teleport::run_teleport_responder`]'s does.
pub(crate) fn run_estate_responder(
    core: Arc<GridCore>,
    shared: SharedSim,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(respond(core, shared))
}

/// [`run_estate_responder`]'s loop.
async fn respond(core: Arc<GridCore>, shared: SharedSim) {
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
            Ok(event) => answer(&core, &shared, event).await,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!("the estate responder missed {missed} events");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Who asked, as the answers need it.
#[derive(Debug, Clone)]
struct Asker {
    /// Its legacy name, as OpenSim writes it into a target's alert.
    name: String,
    /// The region it stands in.
    region: usize,
    /// Whether it holds the estate's powers.
    estate_manager: bool,
    /// How the grid answers the estate.
    policy: EstatePolicy,
}

/// The asking session's agent, as [`Asker`] states it.
async fn asker_of(shared: &SharedSim) -> Asker {
    let state = shared.state.lock().await;
    Asker {
        name: format!("{} {}", state.avatar.first_name, state.avatar.last_name),
        region: state.region,
        estate_manager: state.policy.estate_manager,
        policy: state.estate_policy,
    }
}

/// Answers one event, where it is one of this responder's.
async fn answer(core: &Arc<GridCore>, shared: &SharedSim, event: ServerEvent) {
    match event {
        ServerEvent::FreezeUser { target, action } => {
            freeze(core, shared, target, action).await;
        }
        ServerEvent::EjectUser { target, action } => eject(core, shared, target, action).await,
        ServerEvent::EstateOwnerRequest { method, params, .. } => {
            estate_command(core, shared, &method, &params).await;
        }
        // A god's kick, freeze or unfreeze, over either road: it acts on
        // another avatar's session like the land's freeze does.
        other @ ServerEvent::ClientMessage(_) => {
            crate::god_tools::answer_kick(core, shared, &other).await;
        }
        _other => {}
    }
}

/// The root session of `agent` where it stands in the region `region`.
pub(crate) async fn present_in(
    core: &GridCore,
    agent: AgentKey,
    region: usize,
) -> Option<SharedSim> {
    let shared = core.root_session_of(agent).await?;
    let here = shared.with_state(|state| state.region == region).await;
    here.then_some(shared)
}

/// Where the avatar of `shared` stands.
async fn standing(shared: &SharedSim) -> RegionCoordinates {
    shared.with_sim(|sim| sim.arrival_position().position).await
}

/// Whether the asking session holds the land's powers over the parcel at
/// `at`: an estate manager, the parcel's owner, or a member of the group owning
/// it with `GP_LAND_ADMIN` (OpenSim's `CanEditParcelProperties` for
/// `LandEjectAndFreeze`).
async fn holds_land_powers(shared: &SharedSim, at: RegionCoordinates) -> bool {
    shared
        .with_state(|state| {
            if state.policy.estate_manager {
                return true;
            }
            let owner = state
                .world
                .lock()
                .parcel_at(at.x(), at.y())
                .map(|parcel| parcel.owner);
            let Some(owner) = owner else {
                return false;
            };
            match owner {
                OwnerKey::Agent(owner) => owner == state.avatar.agent_id,
                OwnerKey::Group(group) => state.groups.may(group, POWER_LAND_ADMIN),
            }
        })
        .await
}

/// Tells the asking session `refusal` where the grid answers a refused freeze
/// or eject aloud.
async fn refuse(shared: &SharedSim, asker: &Asker, refusal: (&str, &str)) {
    if asker.policy.land_admin_refusals == LandAdminRefusal::Silent {
        return;
    }
    let (text, key) = refusal;
    let info = [AlertInfo {
        message: key.to_owned(),
        extra_params: String::new(),
    }];
    let now = shared.now();
    let sent = shared
        .with_sim(|sim| sim.send_alert_message(text, &info, &[], now))
        .await;
    if let Err(error) = sent {
        tracing::warn!("refusing a freeze or an eject failed: {error}");
    }
}

/// Sends `text` to the session `shared` as an `AlertMessage`.
async fn alert(shared: &SharedSim, text: &str) {
    let now = shared.now();
    if let Err(error) = shared
        .with_sim(|sim| sim.send_alert_message(text, &[], &[], now))
        .await
    {
        tracing::warn!("an estate action's alert failed: {error}");
    }
}

/// `FreezeUser`: the target frozen for [`FREEZE`] or let go.
async fn freeze(core: &Arc<GridCore>, shared: &SharedSim, target: AgentKey, action: FreezeAction) {
    let asker = asker_of(shared).await;
    let Some(frozen) = present_in(core, target, asker.region).await else {
        tracing::debug!(%target, "a freeze named an avatar not in the region");
        return;
    };
    // The asker's rights first, as for an eject.
    let at = standing(&frozen).await;
    if !holds_land_powers(shared, at).await {
        refuse(shared, &asker, FREEZE_REFUSED).await;
        return;
    }
    // A god is beyond a freeze, and nobody is told.
    if core
        .account_by_agent(target)
        .is_some_and(|account| account.config.god_level >= GOD_LEVEL)
    {
        return;
    }
    match action {
        FreezeAction::Unfreeze => {
            frozen.with_state(|state| state.frozen = None).await;
            alert(&frozen, &format!("{} has unfrozen you.", asker.name)).await;
            alert(shared, UNFROZEN).await;
        }
        _freeze => {
            let number = next_freeze();
            frozen.with_state(|state| state.frozen = Some(number)).await;
            alert(
                &frozen,
                &format!(
                    "{} has frozen you for 30 seconds.  You cannot move or interact with the \
                     world.",
                    asker.name
                ),
            )
            .await;
            alert(shared, FROZEN).await;
            drop(tokio::spawn(wear_off(frozen, number)));
        }
    }
}

/// Ends the freeze `number` of the avatar of `frozen` once it has lasted
/// [`FREEZE`], and tells it — unless it was let go or frozen again since.
async fn wear_off(frozen: SharedSim, number: u64) {
    tokio::time::sleep(FREEZE).await;
    if frozen.is_closed() {
        return;
    }
    let now = frozen.now();
    let told = frozen
        .with_state(|state| {
            if state.frozen != Some(number) {
                return Ok(());
            }
            state.frozen = None;
            let agent = state.avatar.agent_id;
            state
                .sim
                .send_agent_alert_message(agent, false, FREEZE_WORN_OFF, now)
        })
        .await;
    if let Err(error) = told {
        tracing::warn!("telling a freeze wore off failed: {error}");
    }
}

/// `EjectUser`: the target put off the parcel it stands on, and with the ban
/// put on its ban list.
async fn eject(core: &Arc<GridCore>, shared: &SharedSim, target: AgentKey, action: EjectAction) {
    let asker = asker_of(shared).await;
    let Some(ejected) = present_in(core, target, asker.region).await else {
        tracing::debug!(%target, "an eject named an avatar not in the region");
        return;
    };
    // The asker's rights first: OpenSim refuses both ways in silence, so the
    // order shows only where Second Life tells a resident it has no rights —
    // and aditi's resident was told so of an eject of the other test avatar.
    let at = standing(&ejected).await;
    if !asker.estate_manager && !holds_land_powers(shared, at).await {
        refuse(shared, &asker, EJECT_REFUSED).await;
        return;
    }
    // An estate manager or a god is beyond an eject (`IsAdministrator`), and
    // nobody is told.
    let protected = ejected
        .with_state(|state| state.policy.estate_manager)
        .await
        || core
            .account_by_agent(target)
            .is_some_and(|account| account.config.god_level >= GOD_LEVEL);
    if protected {
        return;
    }
    let Some(region) = core.region(asker.region) else {
        return;
    };
    let (parcel, to) = {
        let world = region.world.lock();
        let parcel = world
            .parcel_at(at.x(), at.y())
            .map(|parcel| parcel.local_id);
        let ground = world.edits.ground(&region.config.terrain);
        let to = eject_point(&world, parcel, at, &|x, y| ground.height_at(x, y));
        drop(world);
        (parcel, to)
    };
    crate::teleport::move_in_place(&ejected, &to, None, None).await;
    alert(
        &ejected,
        &format!("You have been ejected by {}", asker.name),
    )
    .await;
    alert(shared, EJECTED).await;
    if action == EjectAction::EjectAndBan
        && let Some(parcel) = parcel
    {
        region
            .world
            .lock()
            .access_list_mut(parcel, ParcelAccessScope::Ban)
            .push(ParcelAccessEntry {
                id: target.uuid(),
                time: 0,
                flags: ParcelAccessFlags::BAN,
            });
    }
}

/// Where an avatar standing at `at` on the parcel `parcel` is ejected to
/// (OpenSim's `GetNearestAllowedPosition` with the parcel excluded): the
/// nearest point of another parcel, or — where the parcel is the whole region
/// — the region's nearest edge, half a metre in; at the avatar's height, or
/// on the ground where that is higher.
fn eject_point(
    world: &crate::world::SceneFixtures,
    parcel: Option<sl_proto::RegionLocalParcelId>,
    at: RegionCoordinates,
    ground: &dyn Fn(f32, f32) -> f32,
) -> sl_types::lsl::Vector {
    /// The size of a parcel cell, in metres.
    const CELL_M: f32 = 4.0;
    /// The width of the region, in metres.
    const REGION_M: f32 = 256.0;
    /// How far in from the edge an avatar ejected to it stands.
    const EDGE_IN_M: f32 = 0.5;
    let mut nearest: Option<(f32, f32, f32)> = None;
    for column in 0_u8..64 {
        for row in 0_u8..64 {
            let x = f32::from(column).mul_add(CELL_M, CELL_M / 2.0);
            let y = f32::from(row).mul_add(CELL_M, CELL_M / 2.0);
            let elsewhere = world
                .parcel_at(x, y)
                .is_some_and(|other| Some(other.local_id) != parcel);
            if !elsewhere {
                continue;
            }
            let (dx, dy) = (x - at.x(), y - at.y());
            let distance = dx.mul_add(dx, dy * dy);
            if nearest.is_none_or(|(_, _, best)| distance < best) {
                nearest = Some((x, y, distance));
            }
        }
    }
    let (x, y) = nearest.map_or_else(
        || {
            let (from_x, from_y) = (at.x().min(REGION_M - at.x()), at.y().min(REGION_M - at.y()));
            if from_x < from_y {
                let x = if at.x() < REGION_M / 2.0 {
                    EDGE_IN_M
                } else {
                    REGION_M - EDGE_IN_M
                };
                (x, at.y())
            } else {
                let y = if at.y() < REGION_M / 2.0 {
                    EDGE_IN_M
                } else {
                    REGION_M - EDGE_IN_M
                };
                (at.x(), y)
            }
        },
        |(x, y, _)| (x, y),
    );
    let lowest = ground(x, y) + crate::AVATAR_CENTRE_ABOVE_GROUND_M;
    sl_types::lsl::Vector {
        x,
        y,
        z: at.z().max(lowest),
    }
}

/// The estate commands that act on another avatar: send it home, send
/// everybody home, kick it, and a ban sending its subject home. Each from an
/// estate manager alone; anybody else's was refused in silence by
/// [`crate::estate`] already.
async fn estate_command(core: &Arc<GridCore>, shared: &SharedSim, method: &str, params: &[String]) {
    let asker = asker_of(shared).await;
    if !asker.estate_manager {
        return;
    }
    let named = |index: usize| {
        params
            .get(index)
            .and_then(|value| value.trim().parse::<uuid::Uuid>().ok())
            .filter(|id| !id.is_nil())
            .map(AgentKey::from)
    };
    match method {
        crate::estate::TELEPORT_HOME_USER => {
            let Some(target) = named(1) else {
                return;
            };
            let Some(sent) = present_in(core, target, asker.region).await else {
                return;
            };
            let core = Arc::clone(core);
            drop(tokio::spawn(async move {
                start_via_location(&sent).await;
                home_or_kick(&core, &sent, HOME_FAILED).await;
            }));
        }
        crate::estate::TELEPORT_HOME_ALL => {
            let everybody = everybody_in(core, asker.region).await;
            let core = Arc::clone(core);
            drop(tokio::spawn(async move {
                for sent in everybody {
                    start_via_location(&sent).await;
                    for teleport in 1..=HOME_ALL_TELEPORTS {
                        // The first's result is not read, as OpenSim does
                        // not read it.
                        if teleport < HOME_ALL_TELEPORTS {
                            let _first = crate::teleport::send_home(&core, &sent).await;
                        } else {
                            home_or_kick(&core, &sent, HOME_ALL_FAILED).await;
                        }
                    }
                }
            }));
        }
        crate::estate::KICK_ESTATE => {
            let Some(target) = named(0) else {
                return;
            };
            if present_in(core, target, asker.region).await.is_some() {
                let _was_in_world = crate::login_endpoint::kick(core, target, KICKED_OUT).await;
            }
        }
        crate::estate::ACCESS_DELTA => {
            let deltas: Vec<EstateAccessDelta> = params
                .get(1)
                .and_then(|value| value.trim().split('.').next()?.parse::<u32>().ok())
                .map(|flags| EstateAccessDelta::all_in(flags).collect())
                .unwrap_or_default();
            let Some(target) = named(2) else {
                return;
            };
            // A change about the estate owner is ignored ([`crate::estate`]).
            if target == core.estate_owner {
                return;
            }
            for delta in &deltas {
                if delta.list() == EstateAccessKind::Managers {
                    manage(core, target, asker.region, delta.is_add()).await;
                }
            }
            if !deltas.contains(&EstateAccessDelta::BannedAgentAdd) {
                return;
            }
            let Some(sent) = present_in(core, target, asker.region).await else {
                return;
            };
            let core = Arc::clone(core);
            drop(tokio::spawn(async move {
                home_or_kick(&core, &sent, BANNED_HOME_FAILED).await;
            }));
        }
        _other => {}
    }
}

/// Gives the sessions of `agent` in the region `region` the estate's powers,
/// or takes them back to what its account holds: a manager added is one from
/// its next request on, as OpenSim asks the estate's list each time
/// (`IsEstateManager`).
async fn manage(core: &GridCore, agent: AgentKey, region: usize, added: bool) {
    let own = core
        .account_by_agent(agent)
        .is_some_and(|account| account.config.estate_manager);
    for shared in core.sessions_of(agent).await {
        shared
            .with_state(|state| {
                if state.region == region {
                    state.policy.estate_manager = own || added;
                    state.sim.set_region_experiences_writable(own || added);
                }
            })
            .await;
    }
}

/// Every root session in the region `region`, in session order.
pub(crate) async fn everybody_in(core: &GridCore, region: usize) -> Vec<SharedSim> {
    let mut sessions: Vec<(u64, SharedSim)> = core
        .sessions
        .lock()
        .await
        .iter()
        .map(|(seq, shared)| (*seq, shared.clone()))
        .collect();
    sessions.sort_unstable_by_key(|(seq, _shared)| *seq);
    let mut here = Vec::new();
    for (_seq, shared) in sessions {
        if shared.is_closed() {
            continue;
        }
        let root_here = shared
            .with_state(|state| state.region == region && state.sim.is_root_agent())
            .await;
        if root_here {
            here.push(shared);
        }
    }
    here
}

/// The teleport start "via location" `EstateModule` sends an avatar before it
/// sends it home.
async fn start_via_location(sent: &SharedSim) {
    let now = sent.now();
    if let Err(error) = sent
        .with_sim(|sim| sim.send_teleport_start(TeleportFlags::VIA_LOCATION, now))
        .await
    {
        tracing::warn!("starting an estate's send-home failed: {error}");
    }
}

/// Sends the avatar of `sent` home, or kicks it with `reason` where it has no
/// home to go to.
async fn home_or_kick(core: &Arc<GridCore>, sent: &SharedSim, reason: &str) {
    match crate::teleport::send_home(core, sent).await {
        Ok(Some(_outcome)) => {}
        Ok(None) => {
            let agent = sent.state.lock().await.avatar.agent_id;
            let _was_in_world = crate::login_endpoint::kick(core, agent, reason).await;
        }
        Err(error) => tracing::warn!("sending an avatar home failed: {error}"),
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;
    use sl_types::map::RegionCoordinates;

    use super::eject_point;
    use crate::world::SceneFixtures;

    /// Flat ground at 20 m.
    fn flat(_x: f32, _y: f32) -> f32 {
        20.0
    }

    /// A region that is one parcel ejects to its nearest edge, half a metre
    /// in, at the avatar's height.
    #[test]
    fn a_whole_region_parcel_ejects_to_the_nearest_edge() {
        let world = SceneFixtures::default();
        let parcel = world.parcel_at(10.0, 100.0).map(|parcel| parcel.local_id);
        let to = eject_point(
            &world,
            parcel,
            RegionCoordinates::new(10.0, 100.0, 30.0),
            &flat,
        );
        assert_eq!((to.x, to.y, to.z), (0.5, 100.0, 30.0));
        let to = eject_point(
            &world,
            parcel,
            RegionCoordinates::new(128.0, 250.0, 10.0),
            &flat,
        );
        assert_eq!(
            (to.x, to.y, to.z),
            (128.0, 255.5, 20.0 + crate::AVATAR_CENTRE_ABOVE_GROUND_M)
        );
    }
}
