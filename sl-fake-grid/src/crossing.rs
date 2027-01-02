//! Border crossings: handing an agent from the region it is standing in to the
//! one next door, without a teleport screen.
//!
//! # Why this is scripted
//!
//! A real crossing is a consequence of *movement*: the simulator watches the
//! avatar's position, sees it leave the region rectangle, and hands it over.
//! The fake grid runs no physics and claims no movement authority — it takes the
//! client's word for where the avatar is and never argues — so nothing here can
//! notice a border being reached. A crossing is therefore something a test (or a
//! scripted timeline) *asks for*: [`crate::FakeGrid::cross_agent`].
//!
//! # The wire sequence
//!
//! It mirrors OpenSim's `EntityTransferModule.CrossAgentIntoNewRegionMain`, and
//! differs from a teleport (`teleport.rs`) in three ways that all matter to a
//! viewer:
//!
//! - **No teleport screen.** No `TeleportStart`, no progress keys, no
//!   `TeleportFinish` — one `CrossedRegion` event and the client promotes a
//!   circuit it already holds. The scene is *kept* and re-based onto the new
//!   origin rather than torn down and rebuilt.
//! - **The destination circuit is already open.** It was announced as a
//!   neighbour when the agent arrived where it is now
//!   ([`crate::neighbours`]), which is why the region across the border is
//!   already drawn. The crossing reuses that child session; only a crossing
//!   into a region the announcement missed opens one on the spot.
//! - **The body is the flavour's.** OpenSim states the region's size and puts
//!   a velocity where the wire says `LookAt`; Second Life states no size,
//!   sends a facing, and has the region crossed into greet the agent with a
//!   second `RegionHandshake` ([`crate::ImitatedGrid::neighbour_policy`]).
//! - **The source is not retired.** It becomes a *child* agent
//!   (`SimSession::make_child_agent`) and keeps streaming, because the region
//!   you just walked out of is still in front of you. A teleport's source is
//!   retired outright with `DisableSimulator`; a crossing retires only the
//!   children that have dropped out of view
//!   (`neighbours::retire_distant_children`).
//!
//! A neighbour rated above the agent's maturity preference is not crossed into
//! on a grid that checks: the region the agent is in sends an alert and keeps
//! it.
//!
//! The departing avatar's object is deliberately **not** killed on the source
//! circuit — see `SimSession::make_child_agent` for why.

use std::sync::Arc;
use std::time::Duration;

use sl_proto::{AlertInfo, CrossedRegionInfo, Maturity, ServerEvent};
use sl_types::lsl::Vector;
use sl_types::map::RegionCoordinates;

use crate::driver::SharedSim;
use crate::error::Error;
use crate::imitates::{MATURITY_ENTRY_REFUSAL_ALERT, MATURITY_REFUSAL_REASON, TeleportPolicy};
use crate::neighbours;
use crate::runtime::{CrossingNotice, GridCore, SessionRole};

/// How long the grid waits for the client to complete its movement into the
/// region across the border before it gives the crossing up.
///
/// Shorter than the teleport budget: a crossing promotes a circuit the client
/// already holds, so the only thing being waited for is one `CrossedRegion`
/// making the round trip and one `CompleteAgentMovement` coming back.
pub const CROSSING_ARRIVAL_TIMEOUT: Duration = Duration::from_secs(15);

/// Walks the agent of `source` over the border into the region at
/// `region_index` — see the module docs for the sequence. Returns the
/// destination session.
///
/// # Errors
///
/// [`Error::NotRootAgent`] when the source's agent is not actually here,
/// [`Error::UnknownRegion`] for a bad region index, [`Error::NotAdjacent`] when
/// the destination does not border the source's region,
/// [`Error::EntryRefused`] when it is rated above the agent's maturity
/// preference on a grid that checks,
/// [`Error::UnknownAccount`] for a session no account owns,
/// [`Error::CrossingTimedOut`] when the client never arrived, and socket errors
/// binding a destination that has to be opened on the spot.
pub(crate) async fn cross_session(
    core: &Arc<GridCore>,
    source: &SharedSim,
    region_index: usize,
    position: RegionCoordinates,
    velocity: Vector,
) -> Result<SharedSim, Error> {
    let (source_seq, source_region, ids, agent_id, look_at) = {
        let state = source.state.lock().await;
        if !state.sim.is_root_agent() {
            return Err(Error::NotRootAgent);
        }
        (
            state.seq,
            state.region,
            state.ids,
            state.avatar.agent_id,
            state.sim.arrival_position().look_at.clone(),
        )
    };
    let source_name = core
        .region(source_region)
        .map_or_else(String::new, |entry| entry.config.name.clone());
    let dest = core.region(region_index).ok_or(Error::UnknownRegion {
        region: region_index.to_string(),
    })?;
    let dest_handle = dest.handle();
    let dest_name = dest.config.name.clone();
    if !core.neighbours_of(source_region).contains(&region_index) {
        return Err(Error::NotAdjacent {
            from: source_name,
            to: dest_name,
        });
    }
    check_rating(core, source, region_index).await?;
    let account = core
        .account_by_agent(agent_id)
        .cloned()
        .ok_or(Error::UnknownAccount)?;

    let policy = core.neighbour_policy;
    let region_size = policy.states_region_size.then_some((
        sl_proto::STANDARD_REGION_SIZE_METRES,
        sl_proto::STANDARD_REGION_SIZE_METRES,
    ));

    // The child circuit the neighbour announcement already opened, or — if the
    // policy or a race left none — one announced now. Either way the client
    // holds a circuit to `dest` by the time it reads the `CrossedRegion` that
    // follows in the same event-queue batch.
    let (destination, dest_seq, dest_addr, dest_seed, announced) =
        match core.session_of(agent_id, region_index).await {
            Some(shared) => {
                let (seq, addr, seed) = {
                    let state = shared.state.lock().await;
                    (state.seq, state.udp_addr, state.seed_url.to_string())
                };
                (shared, seq, addr, seed, false)
            }
            None => {
                let prepared = core
                    .prepare_region_session(&account, region_index, ids, None, SessionRole::Child)
                    .await?;
                core.activate_session(&prepared).await;
                let seed = prepared.seed_url.to_string();
                let addr = prepared.udp_addr;
                source
                    .with_sim(|sim| {
                        sim.enqueue_enable_simulator(dest_handle, addr, region_size);
                        sim.enqueue_establish_agent_communication(addr, &seed);
                    })
                    .await;
                (prepared.shared.clone(), prepared.seq, addr, seed, true)
            }
        };

    // Where the avatar lands, which is what the destination's
    // `AgentMovementComplete` will report back. The facing is carried over from
    // the region left behind: an avatar walking over a border does not turn.
    let crossing_look_at = match policy.crossing_look_at {
        // The direction of travel, or — for an agent placed rather than moved
        // — the way it was already facing.
        crate::imitates::CrossingLookAt::Facing => {
            let speed = velocity.x.hypot(velocity.y);
            if speed > f32::EPSILON {
                Vector {
                    x: velocity.x / speed,
                    y: velocity.y / speed,
                    z: 0.0,
                }
            } else {
                look_at.clone()
            }
        }
        crate::imitates::CrossingLookAt::FlightVelocity => velocity,
    };
    {
        let mut state = destination.state.lock().await;
        state.sim.set_arrival_position(position, look_at);
        state.arrived_by = Some(crate::object_crossing::AgentArrival::Crossing);
        if policy.handshake_on_crossing {
            let identity = state.identity.clone();
            state.sim.greet_on_arrival(identity);
        }
    }
    // Subscribe before announcing, or the arrival can slip past.
    let mut dest_events = destination.subscribe_events();
    // What the agent wears walks over with it, under the same full ids.
    crate::attachments::carry(core, source, (agent_id, false), region_index).await;
    crate::inventory::hand_over(source, &destination).await;

    source
        .with_sim(|sim| {
            sim.enqueue_crossed_region(&CrossedRegionInfo {
                agent_id,
                session_id: ids.session_id,
                region_handle: dest_handle,
                dest: dest_addr,
                seed: dest_seed,
                position,
                look_at: crossing_look_at,
                region_size,
            });
        })
        .await;

    let mut shutdown_rx = destination.shutdown_rx.clone();
    let budget = core.handover_timeout.unwrap_or(CROSSING_ARRIVAL_TIMEOUT);
    if !wait_for_arrival(&mut dest_events, &mut shutdown_rx, budget).await {
        tracing::warn!(
            "the crossing of session {source_seq} into {dest_name:?} timed out; the agent stays \
             where it was"
        );
        // A child that was already there is left alone — it is still a
        // neighbour, and the client still holds its circuit. Only one opened
        // for this crossing is taken back down.
        if announced {
            core.remove_session(dest_seq).await;
            destination.with_sim(sl_proto::SimSession::abandon).await;
        }
        crate::attachments::bring_back(core, source, agent_id, region_index).await;
        return Err(Error::CrossingTimedOut);
    }

    // The script walks over the border with the avatar, before the source is
    // demoted: a child session runs no timeline, so a hand-over after the
    // demotion would be a hand-over from a runner that had already stopped.
    crate::timeline::hand_over(source, &destination).await;

    // The region the avatar walked out of stops showing it: its other viewers
    // are sent its `KillObject`, as both live grids send it — a viewer holding
    // the region it walked into is shown it there.
    source
        .with_state(|state| {
            state.sim.make_child_agent();
            let agent = state.avatar.agent_id;
            let mut world = state.world.lock();
            if let Some(local_id) = world.hide_resident(agent) {
                state.publish(crate::world::RegionChange::ResidentLeft { agent, local_id });
            }
            drop(world);
        })
        .await;
    neighbours::retire_distant_children(core, agent_id, region_index).await;
    tracing::info!(
        "crossing: {} {} walked from session {source_seq} into {dest_name} (session {dest_seq})",
        account.config.first_name,
        account.config.last_name,
    );
    // Only lagging subscribers error; the crossing is complete regardless.
    drop(core.crossings_tx.send(CrossingNotice {
        agent_id,
        from_seq: source_seq,
        to_seq: dest_seq,
        region_name: dest_name,
    }));
    Ok(destination)
}

/// Keeps the agent of `source` out of the region at `region_index` when that is
/// rated above the agent's maturity preference and the grid checks
/// ([`NeighbourViewPolicy::refuses_entry_above_preference`](crate::imitates::NeighbourViewPolicy::refuses_entry_above_preference)):
/// the region the agent is in tells it why, and nothing else happens.
///
/// # Errors
///
/// [`Error::EntryRefused`] when the agent is kept out,
/// [`Error::UnknownRegion`] for a bad region index, and the alert's send.
pub(crate) async fn check_rating(
    core: &Arc<GridCore>,
    source: &SharedSim,
    region_index: usize,
) -> Result<(), Error> {
    if !core.neighbour_policy.refuses_entry_above_preference {
        return Ok(());
    }
    let region = core.region(region_index).ok_or(Error::UnknownRegion {
        region: region_index.to_string(),
    })?;
    let rating = region.config.maturity;
    source
        .with_sim(|sim| {
            let stored = sim.agent_preferences().max_access_pref.clone();
            let preference = Maturity::from_login_access(stored.as_deref());
            // An agent that has stated no preference is not refused for one.
            if matches!(preference, Maturity::Unknown) || rating.permitted_by(preference) {
                return Ok(());
            }
            sim.send_alert_message(
                MATURITY_REFUSAL_REASON,
                &[AlertInfo {
                    message: MATURITY_ENTRY_REFUSAL_ALERT.to_owned(),
                    extra_params: TeleportPolicy::maturity_refusal_params(rating.to_sim_access()),
                }],
                &[],
                source.now(),
            )?;
            Err(Error::EntryRefused {
                region: region.config.name.clone(),
            })
        })
        .await
}

/// Waits for the destination's `AgentArrived`, or gives up after `timeout` —
/// the crossing counterpart of the teleport's own wait, and closed / lagged /
/// shutting-down for the same reasons.
async fn wait_for_arrival(
    events: &mut tokio::sync::broadcast::Receiver<ServerEvent>,
    shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
    timeout: Duration,
) -> bool {
    let Some(deadline) = tokio::time::Instant::now().checked_add(timeout) else {
        return false;
    };
    if *shutdown_rx.borrow_and_update() {
        return false;
    }
    loop {
        let received = tokio::select! {
            received = tokio::time::timeout_at(deadline, events.recv()) => received,
            _ = shutdown_rx.changed() => return false,
        };
        match received {
            Ok(Ok(ServerEvent::AgentArrived)) => return true,
            Ok(
                Ok(ServerEvent::Disconnected | ServerEvent::LoggedOut)
                | Err(tokio::sync::broadcast::error::RecvError::Closed),
            )
            | Err(_) => return false,
            Ok(Ok(_)) => {}
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(missed))) => {
                tracing::warn!("the crossing arrival wait missed {missed} events");
            }
        }
    }
}
