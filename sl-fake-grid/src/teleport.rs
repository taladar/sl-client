//! Inter-region teleport: the grid-side sequencing a sans-I/O
//! [`SimSession`] deliberately leaves to its driver.
//!
//! The skeleton is the one both live grids share, and OpenSim's
//! `EntityTransferModule` (`TransferAgent_V2`) spells out: `TeleportStart` on
//! the source (with the progress lines Second Life narrates and OpenSim does
//! not — [`TeleportPolicy`](crate::imitates::TeleportPolicy)), a
//! **second** session in the destination region (a `SimSession` has its
//! region handle fixed at construction, so a teleport is always a new
//! socket/session/CAPS triple), a `TeleportFinish` on the source's event
//! queue naming that destination and its seed — and **nothing announcing the
//! destination ahead of it** — after which the client opens the destination's
//! circuit itself (`UseCircuitCode` + `CompleteAgentMovement`), and, only once
//! the destination saw the arrival, the source's demotion: a source that
//! neighbours the destination becomes a child agent, as a crossing's does and
//! as OpenSim's `MakeChildAgent` does, and any other source circuit is retired
//! with `DisableSimulator`.
//!
//! The absent announcement is the part worth stating, because the grid used to
//! send one. `TransferAgent_V2` says so in the source — "New protocol: send TP
//! Finish directly, without prior ES or EAC. That's what happens in the Linden
//! grid" — and only the legacy `TransferAgent_V1` prefixes the finish with
//! `EnableSimulator` + `EstablishAgentCommunication`, and even then only for a
//! destination outside view range. A destination handed over as a child
//! circuit *before* the finish is indistinguishable, to the client, from a
//! neighbour it has been holding all along, which is how this grid used to make
//! every distant teleport keep the world it should have thrown away.
//!
//! A destination that is genuinely a **neighbour** was of course already
//! announced — by [`crate::neighbours`], as a neighbour, long before any
//! teleport — and this path reuses that session rather than opening a second
//! one for the same region handle.
//!
//! Two entry points share [`teleport_session`]: the per-session
//! responder task answering the client's own requests (location, landmark,
//! home, lure), and the explicit [`crate::FakeGrid::teleport_agent`].

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use sl_proto::{
    AlertInfo, ArrivalPlacement, AssetSource as _, ServerEvent, SimSession, TeleportFinishInfo,
    teleport_strings,
};
use sl_types::map::{RegionCoordinates, TeleportFlags};
use sl_wire::{FakeParcelId, LandmarkAsset, SequenceNumber};
use tokio::sync::{broadcast, watch};

use crate::driver::SharedSim;
use crate::error::Error;
use crate::imitates::{
    CancelAnswer, FinishFlags, LocalLookAt, MATURITY_REFUSAL_ALERT, MATURITY_REFUSAL_REASON,
    RefusalTransport, TeleportPolicy,
};
use crate::runtime::{GridCore, TeleportNotice};

/// How long the grid waits for the client to complete its movement into the
/// destination before it fails the teleport with `timeout_tport` and
/// abandons the destination session (OpenSim's `WaitForAgentArrivedAtDestination`
/// budget is in the same range).
pub const TELEPORT_ARRIVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the grid waits for the client to acknowledge the `TeleportStart`
/// before it sends the `TeleportFinish` anyway.
///
/// A real simulator does not wait for this ack, and does not have to: the
/// handover it performs between the start and the finish is tens of
/// milliseconds of real work (serialising the agent, posting it to the
/// destination simulator, waiting for that simulator to build it). Here the
/// destination is often a neighbour session that is already open, so the two
/// would leave microseconds apart — and they leave on *two transports*, the
/// start over UDP and the finish over the CAPS event queue, whose relative
/// order no client fixes: `sl-client-tokio`'s driver selects over its socket
/// and its event-queue channel without bias, so whichever is ready wins a coin
/// flip. Losing it reorders the client's own teleport phases to
/// finished-then-started. This wait is the happens-before edge that keeps them
/// in the order every viewer expects.
const TELEPORT_START_ACK_TIMEOUT: Duration = Duration::from_secs(2);

/// How often [`wait_for_start_ack`] re-reads the source session's outstanding
/// packets. Over loopback the ack lands within a poll or two.
const TELEPORT_START_ACK_POLL: Duration = Duration::from_millis(2);

/// What a teleport asks for: where, how the arrival is placed, and how it is
/// reported (flags + the progress key the viewer localises).
#[derive(Debug, Clone)]
pub(crate) struct TeleportRequest {
    /// The destination region's index in the grid's region table.
    pub(crate) region: usize,
    /// Where the agent lands.
    pub(crate) arrival: ArrivalPlacement,
    /// The `TeleportFlags` bitfield (how the teleport happened).
    pub(crate) flags: u32,
    /// The `TeleportProgress` key naming the kind of teleport, on a grid that
    /// names it (`sending_home` / `sending_landmark`); `None` for a teleport
    /// to a location, which neither grid names.
    pub(crate) kind_line: Option<&'static str>,
    /// Whether the client asked for this teleport itself. Only such a
    /// teleport can be cancelled or refused for the agent's maturity
    /// preference; one the grid decided on is carried out.
    pub(crate) client_requested: bool,
}

/// A teleport the grid refuses: what the client is told, and how much of the
/// teleport it saw before the refusal on a grid that starts one first.
#[derive(Debug, Clone)]
pub(crate) struct Refusal {
    /// The flags of the `TeleportStart` and progress lines.
    flags: u32,
    /// Whether a grid that starts a teleport before refusing it had started
    /// this one. Second Life refuses a lure into a region above the agent's
    /// maturity preference with the failure alone.
    started: bool,
    /// The progress lines sent ahead of the failure (event-queue refusals
    /// only: a UDP refusal is sent in place of the start).
    progress: Vec<&'static str>,
    /// The failure reason.
    reason: String,
    /// The alert key and parameters, when they differ from "the reason
    /// again, with no parameters".
    alert: Option<AlertInfo>,
}

impl Refusal {
    /// A refusal whose alert, on a grid that sends one, is its reason again.
    fn plain(flags: u32, progress: Vec<&'static str>, reason: &str) -> Self {
        Self {
            flags,
            started: true,
            progress,
            reason: reason.to_owned(),
            alert: None,
        }
    }
}

/// How a teleport ended.
pub(crate) enum TeleportOutcome {
    /// The destination was the agent's own region: a `TeleportLocal` moved it
    /// in place, no new session.
    Local,
    /// The grid refused the teleport, or the client cancelled it in time; the
    /// client has been told and the agent is where it was.
    Refused,
    /// The agent arrived in the destination session; the source is retired.
    Moved(SharedSim),
}

/// Runs one teleport for the agent of `source` (see the module docs for
/// the wire sequence). A same-region request is answered with
/// `TeleportLocal`.
///
/// # Errors
///
/// [`Error::NotRootAgent`] when the source's agent has not arrived,
/// [`Error::UnknownRegion`] for a bad region index, [`Error::UnknownAccount`]
/// for a session no account owns, [`Error::TeleportTimedOut`] when the
/// client never arrived (the client was told `timeout_tport`), and socket
/// errors binding the destination.
pub(crate) async fn teleport_session(
    core: &Arc<GridCore>,
    source: &SharedSim,
    mut request: TeleportRequest,
) -> Result<TeleportOutcome, Error> {
    let dest_region = core.region(request.region).ok_or(Error::UnknownRegion {
        region: request.region.to_string(),
    })?;

    // Read what the destination session inherits, and reject a session
    // whose agent is not actually here.
    let (source_seq, source_region, ids, agent_id, standing, manages_estate) = {
        let state = source.state.lock().await;
        if !state.sim.is_root_agent() {
            return Err(Error::NotRootAgent);
        }
        (
            state.seq,
            state.region,
            state.ids,
            state.avatar.agent_id,
            state.sim.arrival_position().position,
            state.policy.estate_manager,
        )
    };
    let policy = core.teleport_policy;

    // The region's telehub, where its estate does not allow direct teleport:
    // it has the say before any landing point (OpenSim's
    // `CheckLocalTPLandingPoint` and `CheckAndAdjustLandingPoint_OS`).
    let local = source_region == request.region;
    let hub = {
        let world = dest_region.world.lock();
        let aim = vector_of(request.arrival.position);
        if local {
            crate::telehubs::routed_local_teleport(
                &world,
                (&vector_of(standing), &aim),
                manages_estate,
                request.flags,
            )
        } else if crate::telehubs::routes(request.flags) {
            crate::telehubs::routed_arrival(&world, &aim).map(crate::telehubs::LocalRouting::To)
        } else {
            None
        }
    };
    let routed = match hub {
        Some(crate::telehubs::LocalRouting::NoCloser) => {
            let refusal = Refusal::plain(
                request.flags | policy.local_flags,
                Vec::new(),
                policy.no_closer,
            );
            report_refusal(source, &policy, &refusal).await;
            return Ok(TeleportOutcome::Refused);
        }
        Some(crate::telehubs::LocalRouting::To(spawn)) => {
            request.arrival.position = RegionCoordinates::new(spawn.x, spawn.y, spawn.z);
            None
        }
        // A parcel's landing point, on a grid that routes to it.
        None => landing_point(core, &request, agent_id),
    };
    if let Some(landing) = routed {
        // A local teleport the landing point brings no closer fails, before
        // anything moves (OpenSim's `CheckLocalTPLandingPoint`, which mimics
        // Second Life; aditi refused a teleport routed no closer with this).
        let aim = request.arrival.position;
        if local && distance(standing, aim) < distance(landing.position, aim) {
            let refusal = Refusal::plain(
                request.flags | policy.local_flags,
                Vec::new(),
                policy.no_closer,
            );
            report_refusal(source, &policy, &refusal).await;
            return Ok(TeleportOutcome::Refused);
        }
        request.arrival = landing;
    }

    // A simulator never leaves an avatar under its ground: a place below the
    // terrain — a map teleport asks for height 0 — lands on it (OpenSim's
    // `ScenePresence` lifts it to the ground), with the avatar's centre half
    // its height above. The fake grid runs no physics, so nothing else would.
    let wanted = request.arrival.position;
    let ground = dest_region
        .world
        .lock()
        .edits
        .ground(&dest_region.config.terrain)
        .height_at(wanted.x(), wanted.y());
    if wanted.z() < ground {
        request.arrival.position = RegionCoordinates::new(
            wanted.x(),
            wanted.y(),
            ground + crate::AVATAR_CENTRE_ABOVE_GROUND_M,
        );
    }
    let dest_handle = dest_region.handle();
    let dest_name = dest_region.config.name.clone();
    let sim_access = dest_region.config.maturity.to_sim_access();
    let account = core
        .account_by_agent(agent_id)
        .cloned()
        .ok_or(Error::UnknownAccount)?;
    // A teleport takes the avatar off its seat, on both grids
    // (`sit-stand`): the object's scripts hear it stand.
    source
        .with_state(|state| {
            let _stood = crate::seating::stand(&mut state.world.lock(), agent_id);
            let _was = state.sim.unseat_agent();
        })
        .await;

    if local {
        // A home or a landmark teleport carries its kind alone; the grid's
        // local flag is a location's and a lure's.
        let flags = if request.kind_line.is_some() {
            request.flags
        } else {
            request.flags | policy.local_flags
        };
        let look_at = local_look_at(policy.local_look_at, &request.arrival);
        source
            .with_state(|state| {
                let now = source.now();
                let sim = &mut state.sim;
                sim.send_teleport_start(flags, now)?;
                // A home or a landmark teleport is named on a grid that names
                // the kind, local or not (`landmarks-home`, 2026-10-19).
                if policy.names_the_kind
                    && let Some(line) = request.kind_line
                {
                    sim.send_teleport_progress(line, flags, now)?;
                }
                // An accepted lure is the one other local teleport Second Life
                // puts a line into.
                if request.flags & TeleportFlags::VIA_LURE != 0
                    && let Some(line) = policy.lure_line
                {
                    sim.send_teleport_progress(line, flags, now)?;
                }
                // Where the agent now stands: what the region measures chat
                // range from, and what a later movement completes to.
                sim.set_arrival_position(request.arrival.position, request.arrival.look_at.clone());
                sim.send_teleport_local(request.arrival.position, look_at, flags, now)?;
                // The avatar has moved, and a simulator says so: OpenSim's
                // `ScenePresence.Teleport` sends the presence's update to
                // every client the moment it is placed. The fake grid runs no
                // physics, so without this the avatar would go on standing,
                // for everyone, where it was.
                let landing = request.arrival.position;
                state.world.lock().objects.move_wearer(
                    state.avatar.agent_id,
                    &sl_types::lsl::Vector {
                        x: landing.x(),
                        y: landing.y(),
                        z: landing.z(),
                    },
                );
                let avatar = crate::world::avatar_prim(
                    state.world.lock().avatar_id(state.avatar.agent_id),
                    &state.avatar,
                    sl_types::lsl::Vector {
                        x: landing.x(),
                        y: landing.y(),
                        z: landing.z(),
                    },
                );
                let sent =
                    crate::world::send_objects(&mut state.sim, core::slice::from_ref(&avatar), now);
                // The region's other viewers are shown it where it landed.
                let mut world = state.world.lock();
                if let Some(shown) = world.reshow_resident(state.avatar.agent_id, &avatar) {
                    state.publish(shown);
                }
                drop(world);
                crate::driver::refresh_privacy(state, now);
                sent
            })
            .await?;
        return Ok(TeleportOutcome::Local);
    }

    // The lines this grid narrates the teleport with: the kind, on a grid
    // that names it, then the grid's own.
    let mut lines: Vec<&'static str> = Vec::new();
    if policy.names_the_kind {
        lines.extend(request.kind_line);
    }
    if request.flags & TeleportFlags::VIA_LURE != 0 {
        lines.extend(policy.lure_line);
    }
    lines.extend_from_slice(policy.progress);

    // A region rated above what the agent has said it wants to see is refused
    // by a grid that checks, once it has got as far as sending the agent — so
    // after every line. Only a location request or an accepted lure: the home
    // teleport of an agent set to General into an Adult home region went
    // through on aditi. The lure is refused with the failure alone — no
    // start, no line.
    let via_lure = request.flags & TeleportFlags::VIA_LURE != 0;
    if policy.enforces_maturity_preference
        && request.client_requested
        && (via_lure || request.flags & TeleportFlags::VIA_LOCATION != 0)
    {
        let stored = source
            .with_sim(|sim| sim.agent_preferences().max_access_pref.clone())
            .await;
        let preference = sl_proto::Maturity::from_login_access(stored.as_deref());
        let wanted = dest_region.config.maturity;
        // An agent that has stated no preference is not refused for one.
        if !matches!(preference, sl_proto::Maturity::Unknown) && !wanted.permitted_by(preference) {
            let refusal = Refusal {
                flags: request.flags,
                started: !via_lure,
                progress: if via_lure { Vec::new() } else { lines },
                reason: MATURITY_REFUSAL_REASON.to_owned(),
                alert: Some(AlertInfo {
                    message: MATURITY_REFUSAL_ALERT.to_owned(),
                    extra_params: TeleportPolicy::maturity_refusal_params(sim_access),
                }),
            };
            report_refusal(source, &policy, &refusal).await;
            return Ok(TeleportOutcome::Refused);
        }
    }

    // The black screen goes up, and the viewer learns what is happening. The
    // sequence number of the last of these is kept so the finish can be held
    // behind the client's acknowledgement of it
    // ([`TELEPORT_START_ACK_TIMEOUT`]): the start, on a grid that narrates
    // nothing, and otherwise the final line — a finish that overtook a
    // progress line would hand the client the lines of a teleport it has
    // already been told is over.
    let start_sequence = source
        .with_sim(|sim| {
            let now = source.now();
            let mut last = sim.next_outgoing_sequence();
            sim.send_teleport_start(request.flags, now)?;
            for line in &lines {
                last = sim.next_outgoing_sequence();
                sim.send_teleport_progress(line, request.flags, now)?;
            }
            Ok::<_, sl_proto::Error>(last)
        })
        .await?;

    // The destination session. A neighbour of the source is already open as a
    // child circuit ([`crate::neighbours`]) — reuse it, or the client is handed
    // two simulators for one region handle and streams the destination's scene
    // twice. Otherwise a fresh one, registered before the finish names it: the
    // client contacts the destination the moment the `TeleportFinish` arrives,
    // and an unregistered `/sim/<seq>/…` answers 404 to the seed it POSTs.
    let (dest, dest_seq, dest_addr, dest_seed, opened_here) =
        match core.session_of(agent_id, request.region).await {
            Some(shared) => {
                let (seq, addr, seed) = {
                    let state = shared.state.lock().await;
                    (state.seq, state.udp_addr, state.seed_url.to_string())
                };
                shared
                    .with_sim(|sim| {
                        sim.set_arrival_position(
                            request.arrival.position,
                            request.arrival.look_at.clone(),
                        );
                    })
                    .await;
                (shared, seq, addr, seed, false)
            }
            None => {
                let prepared = core
                    .prepare_region_session(
                        &account,
                        request.region,
                        ids,
                        Some(request.arrival.clone()),
                        crate::runtime::SessionRole::Root,
                    )
                    .await?;
                core.activate_session(&prepared).await;
                (
                    prepared.shared.clone(),
                    prepared.seq,
                    prepared.udp_addr,
                    prepared.seed_url.to_string(),
                    true,
                )
            }
        };
    // What the agent has told the grid about itself goes where the agent
    // goes: the destination session answers the preferences capability next.
    let preferences = source.with_sim(|sim| sim.agent_preferences().clone()).await;
    dest.with_sim(|sim| sim.merge_agent_preferences(&preferences))
        .await;
    dest.with_state(|state| {
        state.arrived_by = Some(crate::object_crossing::AgentArrival::Teleport);
    })
    .await;
    // Subscribe before the finish goes out, or the arrival can slip past.
    let mut dest_events = dest.subscribe_events();

    let finish = TeleportFinishInfo {
        agent_id,
        location_id: policy.finish_location_id,
        dest: dest_addr,
        region_handle: dest_handle,
        seed: dest_seed,
        sim_access,
        teleport_flags: match policy.finish_flags {
            FinishFlags::TheKind => request.flags,
            FinishFlags::ViaLocation => {
                TeleportFlags::VIA_LOCATION | (request.flags & TeleportFlags::IS_FLYING)
            }
        },
        region_size: policy.finish_states_region_size.then_some((
            sl_proto::STANDARD_REGION_SIZE_METRES,
            sl_proto::STANDARD_REGION_SIZE_METRES,
        )),
    };
    // Everything below reaches the client over the CAPS event queue, which
    // races the UDP `TeleportStart` above unless the client has already taken
    // delivery of it. Preparing the destination has run concurrently with the
    // ack, so on a healthy circuit this has usually already come back.
    if !wait_for_start_ack(source, start_sequence).await {
        tracing::debug!(
            "teleport of session {source_seq}: no TeleportStart ack within \
             {TELEPORT_START_ACK_TIMEOUT:?}; sending the finish regardless"
        );
    }

    // The last moment a cancel counts: the client's `TeleportCancel` for this
    // request, if it sent one, was on the wire before its acknowledgement of
    // the start. A grid that honours it abandons the teleport here and says
    // so; one that does not carries on, and the client that cancelled is moved
    // anyway.
    if request.client_requested
        && let CancelAnswer::Failed { reason, alert } = policy.cancel
        && source.with_sim(SimSession::take_teleport_cancel).await
    {
        if opened_here {
            core.remove_session(dest_seq).await;
            dest.with_sim(SimSession::abandon).await;
        }
        let answer = AlertInfo {
            message: alert.to_owned(),
            extra_params: String::new(),
        };
        source
            .with_sim(|sim| send_failure(sim, &policy, reason, Some(&answer), source.now()))
            .await?;
        return Ok(TeleportOutcome::Refused);
    }

    // What the agent wears goes with it, under the same full ids; and the
    // region it leaves kills its avatar — for the agent itself before it
    // arrives and for the viewers left behind, never what it wears — where
    // the grid kills it, and tells nobody anything where it does not
    // (`attachments`, 2026-10-20).
    crate::attachments::carry(core, source, (agent_id, true), request.region).await;
    crate::inventory::hand_over(source, &dest).await;
    source
        .with_state(|state| {
            let mut world = state.world.lock();
            let kills = world.attachments.teleport_kills_avatar;
            let shown = world.hide_resident(agent_id);
            if kills && let Some(local_id) = shown {
                if let Err(error) = state.sim.send_kill_object(&[local_id], source.now()) {
                    tracing::warn!("killing the departing avatar failed: {error}");
                }
                state.publish(crate::world::RegionChange::ResidentLeft {
                    agent: agent_id,
                    local_id,
                });
            }
            drop(world);
        })
        .await;
    source
        .with_sim(|sim| {
            // The destination is **not** announced first. `TransferAgent_V2`
            // sends the finish on its own — "New protocol: send TP Finish
            // directly, without prior ES or EAC. That's what happens in the
            // Linden grid" — and only the legacy `TransferAgent_V1` puts an
            // `EnableSimulator` + `EstablishAgentCommunication` in front of it,
            // and then only for a destination outside view range. The reference
            // viewer needs no announcement either: `process_teleport_finish`
            // sends `UseCircuitCode` to the address the finish names whether or
            // not it already holds that region.
            //
            // The difference is not cosmetic. A client that is handed the
            // destination as a child circuit before the finish cannot tell a
            // teleport destination from a neighbour it has been holding all
            // along, so it keeps the departed world instead of dropping it —
            // which is exactly how this grid made every distant teleport report
            // `world_reset = false`. See the roadmap task
            // `viewer-teleport-never-resets-the-world`.
            sim.enqueue_teleport_finish(&finish);
            Ok::<(), sl_proto::Error>(())
        })
        .await?;

    let mut shutdown_rx = dest.shutdown_rx.clone();
    let budget = core.handover_timeout.unwrap_or(TELEPORT_ARRIVAL_TIMEOUT);
    if !wait_for_arrival(&mut dest_events, &mut shutdown_rx, budget).await {
        tracing::warn!(
            "teleport of session {source_seq} to {dest_name:?} timed out; abandoning session \
             {dest_seq}"
        );
        // Only a session opened for this teleport is abandoned. A child circuit
        // that was already there is a neighbour the client still holds, and
        // tearing it down would punish it for a teleport that failed.
        if opened_here {
            core.remove_session(dest_seq).await;
            dest.with_sim(SimSession::abandon).await;
        }
        crate::attachments::bring_back(core, source, agent_id, request.region).await;
        if let Err(error) = source
            .with_sim(|sim| {
                send_failure(
                    sim,
                    &policy,
                    teleport_strings::TIMEOUT_TPORT,
                    None,
                    source.now(),
                )
            })
            .await
        {
            tracing::warn!("reporting the teleport timeout failed: {error}");
        }
        return Err(Error::TeleportTimedOut);
    }

    // The avatar is in the destination, so its script is too: a timeline
    // belongs to the avatar running it, not to the region it started in. Done
    // before the source is retired, and for a client-initiated teleport as much
    // as for a scripted one ([`crate::timeline::hand_over`]).
    crate::timeline::hand_over(source, &dest).await;

    // The avatar is in the destination, and the client now holds the source
    // as a child circuit. A source that neighbours the destination stays one,
    // as both live grids keep a child agent there: OpenSim demotes the very
    // presence the agent left, so a script there finds the agent at every
    // moment of the teleport (`comms/owner-away`). Any other source is
    // retired.
    let source_region = source.with_state(|state| state.region).await;
    if core.neighbours_of(request.region).contains(&source_region) {
        source
            .with_state(|state| state.sim.make_child_agent())
            .await;
    } else {
        if let Err(error) = source
            .with_sim(|sim| sim.retire_circuit(source.now()))
            .await
        {
            tracing::warn!("retiring the source circuit failed: {error}");
        }
        core.remove_session(source_seq).await;
    }
    // The neighbours of the region left behind are neighbours no longer. A
    // crossing has always retired them; a teleport used to leave one open
    // circuit per region the agent had ever bordered, still streaming to a
    // client that has moved to the far side of the grid. The destination's own
    // neighbours are announced by its arrival, and this keeps only those.
    crate::neighbours::retire_distant_children(core, agent_id, request.region).await;
    tracing::info!(
        "teleport: {} {} moved from session {source_seq} to {dest_name} (session {dest_seq})",
        account.config.first_name,
        account.config.last_name,
    );
    // Only lagging subscribers error; the teleport is complete regardless.
    drop(core.teleports_tx.send(TeleportNotice {
        agent_id,
        from_seq: source_seq,
        to_seq: dest_seq,
        region_name: dest_name,
    }));
    Ok(TeleportOutcome::Moved(dest))
}

/// Which way a `TeleportLocal` says the agent faces, as each grid does.
fn local_look_at(rule: LocalLookAt, arrival: &ArrivalPlacement) -> sl_types::lsl::Vector {
    match rule {
        // OpenSim flattens what was asked for (`lookAt.Z = 0f`) and faces east
        // when nothing horizontal is left.
        LocalLookAt::Requested => {
            let asked = &arrival.look_at;
            if asked.x.abs() < 0.01 && asked.y.abs() < 0.01 {
                sl_types::lsl::Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                }
            } else {
                sl_types::lsl::Vector {
                    x: asked.x,
                    y: asked.y,
                    z: 0.0,
                }
            }
        }
        LocalLookAt::TowardsRegionOrigin => {
            let at = arrival.position;
            let length = at
                .x()
                .mul_add(at.x(), at.y().mul_add(at.y(), at.z() * at.z()))
                .sqrt();
            if length > f32::EPSILON {
                sl_types::lsl::Vector {
                    x: -at.x() / length,
                    y: -at.y() / length,
                    z: -at.z() / length,
                }
            } else {
                arrival.look_at.clone()
            }
        }
    }
}

/// Where `agent_id`'s home is: where the account last set it, and until it
/// has, its start region at the centre.
fn home_of(
    core: &GridCore,
    agent_id: sl_types::key::AgentKey,
) -> Option<(usize, ArrivalPlacement)> {
    let stored = core.homes.get(agent_id).and_then(|home| {
        core.region_by_id(home.region_id).map(|region| {
            (
                region,
                ArrivalPlacement {
                    position: home.position,
                    look_at: home.look_at,
                },
            )
        })
    });
    stored.or_else(|| {
        core.account_by_agent(agent_id)
            .and_then(|account| core.start_region(account))
            .map(|region| (region, ArrivalPlacement::default()))
    })
}

/// The region and position the landmark asset `landmark` names, from the
/// grid-wide store: a landmark is an asset like any other, and the region the
/// agent happens to be standing in has nothing to do with whether the grid
/// holds it.
fn landmark_place(
    core: &GridCore,
    landmark: sl_proto::AssetKey,
) -> Option<(usize, RegionCoordinates)> {
    let body = core
        .assets
        .read()
        .get(landmark)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    let asset = body.and_then(|text| sl_wire::parse_landmark(&text).ok())?;
    let region = match &asset {
        LandmarkAsset::Regional { region_id, .. } => core.region_by_id(*region_id),
        LandmarkAsset::Global(global) => global.split().and_then(|(grid, _)| {
            core.region_by_handle(sl_wire::RegionHandle::from_grid(grid.x(), grid.y()))
        }),
    }?;
    let position = asset.local_position()?;
    Some((region, position))
}

/// `at` as a vector.
const fn vector_of(at: RegionCoordinates) -> sl_types::lsl::Vector {
    sl_types::lsl::Vector {
        x: at.x(),
        y: at.y(),
        z: at.z(),
    }
}

/// The straight-line distance between two places in a region.
fn distance(from: RegionCoordinates, to: RegionCoordinates) -> f32 {
    let (dx, dy, dz) = (to.x() - from.x(), to.y() - from.y(), to.z() - from.z());
    dx.mul_add(dx, dy.mul_add(dy, dz * dz)).sqrt()
}

/// Where a teleport into a parcel with a landing point lands instead of its
/// aim, on a grid that routes to it ([`TeleportPolicy::landing`]):
/// the parcel's landing point, facing its look-at when it has one, for anyone
/// but the parcel's owner and for every teleport but a lure. [`None`] where
/// nothing routes it.
fn landing_point(
    core: &GridCore,
    request: &TeleportRequest,
    agent: sl_types::key::AgentKey,
) -> Option<ArrivalPlacement> {
    if core.teleport_policy.landing != crate::imitates::LandingRouting::ToTheLandingPoint
        || request.flags & TeleportFlags::VIA_LURE != 0
    {
        return None;
    }
    let region = core.region(request.region)?;
    let aim = request.arrival.position;
    let (landing_type, owner, at, look) =
        region
            .world
            .lock()
            .parcel_at(aim.x(), aim.y())
            .map(|parcel| {
                (
                    parcel.landing_type,
                    parcel.owner,
                    parcel.user_location,
                    parcel.user_look_at,
                )
            })?;
    if landing_type != sl_proto::LandingType::LandingPoint
        || owner == sl_types::key::OwnerKey::Agent(agent)
    {
        return None;
    }
    if at.x().abs() < f32::EPSILON && at.y().abs() < f32::EPSILON && at.z().abs() < f32::EPSILON {
        return None;
    }
    let look_at = if look.length() < f32::EPSILON {
        request.arrival.look_at.clone()
    } else {
        sl_types::lsl::Vector {
            x: look.x(),
            y: look.y(),
            z: look.z(),
        }
    };
    Some(ArrivalPlacement {
        position: at,
        look_at,
    })
}

/// `osLocalTeleportAgent` of an agent (OpenSim's
/// `ScenePresence.LocalTeleport`): no teleport sequence — the avatar stood up
/// if it sits and put at `position`, which the script's call kept in the
/// region and above the ground, given `velocity` if one is given, and shown
/// there to every viewer; with `announced`, its viewer is told of the move as
/// a local teleport looking the way given (or as it looked), flying or not as
/// given (or as it was).
pub(crate) async fn move_in_place(
    source: &SharedSim,
    position: &sl_types::lsl::Vector,
    velocity: Option<&sl_types::lsl::Vector>,
    announced: Option<(Option<sl_types::lsl::Vector>, Option<bool>)>,
) {
    let moved = source
        .with_state(|state| place(state, position, velocity, announced, source.now()))
        .await;
    if let Err(error) = moved {
        tracing::warn!("a script's local teleport failed: {error}");
    }
}

/// [`move_in_place`] under the session's lock: the avatar of `state` stood up
/// and put at `position`, given `velocity` if one is given, shown there to
/// every viewer, and with `announced` told of it as a local teleport.
///
/// # Errors
///
/// When the local teleport or the avatar's update cannot be queued.
pub(crate) fn place(
    state: &mut crate::driver::SimState,
    position: &sl_types::lsl::Vector,
    velocity: Option<&sl_types::lsl::Vector>,
    announced: Option<(Option<sl_types::lsl::Vector>, Option<bool>)>,
    now: std::time::Instant,
) -> Result<(), sl_proto::Error> {
    let agent = state.avatar.agent_id;
    let _stood = crate::seating::stand(&mut state.world.lock(), agent);
    let _was = state.sim.unseat_agent();
    let landing = RegionCoordinates::new(position.x, position.y, position.z);
    let mut look_at = state.sim.arrival_position().look_at.clone();
    if let Some((Some(look), _fly)) = &announced {
        look_at = look.clone();
    }
    state.sim.set_arrival_position(landing, look_at.clone());
    if let Some((_look, fly)) = &announced {
        let flying =
            fly.unwrap_or_else(|| state.motion.posture() == crate::movement::Posture::Flying);
        let flags = if flying {
            TeleportFlags::VIA_LOCATION | TeleportFlags::IS_FLYING
        } else {
            TeleportFlags::VIA_LOCATION
        };
        state
            .sim
            .send_teleport_local(landing, look_at, flags, now)?;
    }
    if let Some(velocity) = velocity {
        state.motion.launch(velocity.clone());
    }
    let mut world = state.world.lock();
    world.objects.move_wearer(agent, position);
    let avatar = crate::world::avatar_prim(world.avatar_id(agent), &state.avatar, position.clone());
    drop(world);
    let sent = crate::world::send_objects(&mut state.sim, core::slice::from_ref(&avatar), now);
    let mut world = state.world.lock();
    if let Some(shown) = world.reshow_resident(agent, &avatar) {
        state.publish(shown);
    }
    drop(world);
    crate::driver::refresh_privacy(state, now);
    sent
}

/// Sends the agent of `source` home on the grid's own word — an estate
/// manager's `teleporthomeuser`, a ban (OpenSim's `Scene.TeleportClientHome`):
/// a home teleport as the client's own request of it is run, carried out
/// whatever the agent's maturity preference, and awaited. [`None`] when the
/// agent has no home to go to, and nothing was sent.
///
/// # Errors
///
/// As [`teleport_session`].
pub(crate) async fn send_home(
    core: &Arc<GridCore>,
    source: &SharedSim,
) -> Result<Option<TeleportOutcome>, Error> {
    let agent = source.state.lock().await.avatar.agent_id;
    let Some((region, arrival)) = home_of(core, agent) else {
        return Ok(None);
    };
    let request = TeleportRequest {
        region,
        arrival,
        flags: TeleportFlags::VIA_HOME | core.teleport_policy.kind_flags,
        kind_line: Some(teleport_strings::SENDING_HOME),
        client_requested: false,
    };
    teleport_session(core, source, request).await.map(Some)
}

/// Hands a teleport a script of the region at `index` asked for
/// (`llTeleportAgent`, `llTeleportAgentGlobalCoords`, `llTeleportAgentHome`)
/// to the teleport machinery, on a task of its own: a teleport waits on the
/// client — for its acknowledgement, its arrival — and on the region's own
/// next tick for what the avatar wears, so the tick that asked cannot wait for
/// it. An avatar that has left the region since is not sent.
///
/// A place in the region or at global coordinates is a teleport to a location
/// (Second Life marks the second `VIA_GLOBAL_COORDS`), a landmark one by
/// landmark and home one home, each as the client's own request of that kind
/// is run. Once the avatar has moved, a grid that alerts it is sent `alert`
/// ([`TeleportPolicy::scripted_alert`]).
pub(crate) async fn scripted(
    core: &Arc<GridCore>,
    index: usize,
    agent: sl_types::key::AgentKey,
    destination: sl_lsl_runtime::vm::avatars::Destination,
    alert: Option<String>,
) {
    use sl_lsl_runtime::vm::avatars::Destination;
    let Some(source) = core.root_session_of(agent).await else {
        tracing::debug!(%agent, "a script teleported an avatar no longer in world");
        return;
    };
    if source.with_state(|state| state.region).await != index {
        tracing::debug!(%agent, "a script teleported an avatar that has left its region");
        return;
    }
    let policy = core.teleport_policy;
    let place = |position: &sl_types::lsl::Vector| {
        RegionCoordinates::new(position.x, position.y, position.z)
    };
    let resolved: Result<TeleportRequest, Refusal> = match destination {
        Destination::Local { position, look_at } => Ok(TeleportRequest {
            region: index,
            arrival: ArrivalPlacement {
                position: place(&position),
                look_at,
            },
            flags: TeleportFlags::VIA_LOCATION,
            kind_line: None,
            client_requested: false,
        }),
        Destination::Global {
            corner,
            position,
            look_at,
        } => {
            let flags = policy.scripted_global_flags;
            match core.region_at_corner(corner) {
                Some(region) => Ok(TeleportRequest {
                    region,
                    arrival: ArrivalPlacement {
                        position: place(&position),
                        look_at,
                    },
                    flags,
                    kind_line: None,
                    client_requested: false,
                }),
                None => Err(Refusal::plain(
                    flags,
                    policy.progress.first().copied().into_iter().collect(),
                    policy.unknown_region,
                )),
            }
        }
        // OpenSim's `RequestTeleportLocation` by name: a teleport to a
        // location, or the failure naming the region it could not find.
        Destination::Region {
            name,
            position,
            look_at,
        } => match core.region_named(&name) {
            Some(region) => Ok(TeleportRequest {
                region,
                arrival: ArrivalPlacement {
                    position: place(&position),
                    look_at,
                },
                flags: TeleportFlags::VIA_LOCATION,
                kind_line: None,
                client_requested: false,
            }),
            // Refused before any teleport starts (`SendTeleportFailed`).
            None => Err(Refusal {
                flags: TeleportFlags::VIA_LOCATION,
                started: false,
                progress: Vec::new(),
                reason: format!("The region '{name}' could not be found."),
                alert: None,
            }),
        },
        Destination::Moved {
            position,
            velocity,
            announced,
        } => {
            move_in_place(&source, &position, velocity.as_ref(), announced).await;
            return;
        }
        Destination::Landmark { asset, look_at } => {
            let flags = TeleportFlags::VIA_LANDMARK | policy.kind_flags;
            let line = teleport_strings::SENDING_LANDMARK;
            let found = uuid::Uuid::parse_str(&asset)
                .ok()
                .and_then(|asset| landmark_place(core, sl_proto::AssetKey::from(asset)));
            match found {
                Some((region, position)) => Ok(TeleportRequest {
                    region,
                    arrival: ArrivalPlacement { position, look_at },
                    flags,
                    kind_line: Some(line),
                    client_requested: false,
                }),
                None => Err(Refusal::plain(
                    flags,
                    if policy.names_the_kind {
                        vec![line]
                    } else {
                        Vec::new()
                    },
                    policy.unknown_landmark,
                )),
            }
        }
        Destination::Home => {
            let flags = TeleportFlags::VIA_HOME | policy.kind_flags;
            let line = teleport_strings::SENDING_HOME;
            match home_of(core, agent) {
                Some((region, arrival)) => Ok(TeleportRequest {
                    region,
                    arrival,
                    flags,
                    kind_line: Some(line),
                    client_requested: false,
                }),
                None => Err(Refusal::plain(
                    flags,
                    if policy.names_the_kind {
                        vec![line]
                    } else {
                        Vec::new()
                    },
                    policy.no_home,
                )),
            }
        }
    };
    let request = match resolved {
        Ok(request) => request,
        Err(refusal) => {
            report_refusal(&source, &policy, &refusal).await;
            return;
        }
    };
    let core = Arc::clone(core);
    drop(tokio::spawn(async move {
        let arrived = match teleport_session(&core, &source, request).await {
            Ok(TeleportOutcome::Local) => Some(source.clone()),
            Ok(TeleportOutcome::Moved(dest)) => Some(dest),
            Ok(TeleportOutcome::Refused) | Err(Error::TeleportTimedOut) => None,
            Err(error) => {
                tracing::warn!(%agent, "a scripted teleport failed: {error}");
                None
            }
        };
        if let (Some(session), Some(alert)) = (arrived, alert)
            && let Err(error) = session
                .with_sim(|sim| sim.send_alert_message(&alert, &[], &[], session.now()))
                .await
        {
            tracing::warn!(%agent, "alerting a scripted teleport failed: {error}");
        }
    }));
}

/// Resolves a client teleport request into a [`TeleportRequest`], or the
/// [`Refusal`] to answer with.
async fn resolve_request(
    core: &GridCore,
    source: &SharedSim,
    event: &ServerEvent,
) -> Option<Result<TeleportRequest, Refusal>> {
    let policy = core.teleport_policy;
    // What a grid that starts a teleport before refusing it had got to: the
    // kind's own line, or the first of its lines for a location.
    let first_line = |kind: Option<&'static str>| -> Vec<&'static str> {
        match kind {
            Some(kind) if policy.names_the_kind => vec![kind],
            _unnamed => policy.progress.first().copied().into_iter().collect(),
        }
    };
    match event {
        ServerEvent::TeleportRequested {
            region_handle,
            position,
            look_at,
        } => Some(core.region_by_handle(*region_handle).map_or_else(
            || {
                Err(Refusal::plain(
                    TeleportFlags::VIA_LOCATION,
                    first_line(None),
                    policy.unknown_region,
                ))
            },
            |region| {
                Ok(TeleportRequest {
                    region,
                    arrival: ArrivalPlacement {
                        position: *position,
                        look_at: look_at.clone(),
                    },
                    flags: TeleportFlags::VIA_LOCATION,
                    kind_line: None,
                    client_requested: true,
                })
            },
        )),
        ServerEvent::TeleportViaLandmark { landmark: None } => {
            // Home: where the account last set it, and until it has, its start
            // region at the centre.
            let agent_id = source.state.lock().await.avatar.agent_id;
            let flags = TeleportFlags::VIA_HOME | policy.kind_flags;
            Some(home_of(core, agent_id).map_or_else(
                || {
                    Err(Refusal::plain(
                        flags,
                        first_line(Some(teleport_strings::SENDING_HOME)),
                        policy.no_home,
                    ))
                },
                |(region, arrival)| {
                    Ok(TeleportRequest {
                        region,
                        arrival,
                        flags,
                        kind_line: Some(teleport_strings::SENDING_HOME),
                        client_requested: true,
                    })
                },
            ))
        }
        ServerEvent::TeleportViaLandmark {
            landmark: Some(landmark),
        } => {
            // The grid-wide store: a landmark is an asset like any other, and
            // the region the agent happens to be standing in has nothing to do
            // with whether the grid holds it.
            Some(landmark_place(core, *landmark).map_or_else(
                || {
                    Err(Refusal::plain(
                        TeleportFlags::VIA_LANDMARK | policy.kind_flags,
                        first_line(Some(teleport_strings::SENDING_LANDMARK)),
                        policy.unknown_landmark,
                    ))
                },
                |(region, position)| {
                    Ok(TeleportRequest {
                        region,
                        arrival: ArrivalPlacement {
                            position,
                            look_at: ArrivalPlacement::default().look_at,
                        },
                        flags: TeleportFlags::VIA_LANDMARK | policy.kind_flags,
                        kind_line: Some(teleport_strings::SENDING_LANDMARK),
                        client_requested: true,
                    })
                },
            ))
        }
        ServerEvent::TeleportViaLure {
            lure_id,
            teleport_flags,
        } => {
            // A lure the grid holds (Second Life's, spent here) leads where
            // its offerer stood; OpenSim packs the destination into the lure
            // id itself (a "fake parcel id": handle + position), which the
            // fake grid reads on either flavour, so that a test can name a
            // destination without an offerer.
            let flags = *teleport_flags | TeleportFlags::VIA_LURE;
            let accepter = source.state.lock().await.avatar.agent_id;
            let held = core.messages.lock().spend_lure(lure_id.get(), accepter);
            let place = held.or_else(|| {
                FakeParcelId::parse(lure_id.get()).map(|place| crate::messages::Place {
                    region_handle: place.region_handle,
                    position: RegionCoordinates::new(
                        f32::from(place.x),
                        f32::from(place.y),
                        f32::from(place.z),
                    ),
                })
            });
            let target = place.and_then(|place| {
                core.region_by_handle(place.region_handle)
                    .map(|region| (region, place.position))
            });
            // A lure the grid cannot honour: OpenSim refuses it as it refuses
            // any region that does not exist, and Second Life says nothing at
            // all — the client's own deadline is what ends that teleport.
            let Some((region, position)) = target else {
                return policy
                    .unknown_lure
                    .map(|reason| Err(Refusal::plain(flags, Vec::new(), reason)));
            };
            Some(Ok(TeleportRequest {
                region,
                arrival: ArrivalPlacement {
                    position,
                    look_at: ArrivalPlacement::default().look_at,
                },
                flags,
                kind_line: None,
                client_requested: true,
            }))
        }
        _ => None,
    }
}
/// Waits until the client has acknowledged the `TeleportStart` sent as
/// `sequence`, giving up after [`TELEPORT_START_ACK_TIMEOUT`] or on the grid
/// shutting down. Returns whether the ack arrived.
///
/// The caller proceeds either way: this orders two messages the client would
/// otherwise see in either order, and an ordering nicety must never be able to
/// strand a teleport. The session is read directly rather than through
/// [`SharedSim::with_sim`] because nothing here mutates it, and a flush per
/// poll would be pure churn.
async fn wait_for_start_ack(source: &SharedSim, sequence: SequenceNumber) -> bool {
    let Some(deadline) = tokio::time::Instant::now().checked_add(TELEPORT_START_ACK_TIMEOUT) else {
        return false;
    };
    let mut shutdown_rx = source.shutdown_rx.clone();
    loop {
        if !source.state.lock().await.sim.is_awaiting_ack(sequence) {
            return true;
        }
        if *shutdown_rx.borrow_and_update() {
            return false;
        }
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => return false,
            () = tokio::time::sleep(TELEPORT_START_ACK_POLL) => {}
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return false;
                }
            }
        }
    }
}

/// Waits for the destination's `AgentArrived`, or gives up after `timeout`
/// (also on a closed or hopelessly lagged event stream, and on the grid
/// shutting down — teardown must not wait out the arrival budget).
async fn wait_for_arrival(
    events: &mut broadcast::Receiver<ServerEvent>,
    shutdown_rx: &mut watch::Receiver<bool>,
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
                | Err(broadcast::error::RecvError::Closed),
            )
            | Err(_) => return false,
            Ok(Ok(_)) => {}
            Ok(Err(broadcast::error::RecvError::Lagged(missed))) => {
                tracing::warn!("teleport arrival wait missed {missed} events");
            }
        }
    }
}

/// The per-session responder: answers the client's own teleport requests
/// (`TeleportLocationRequest`, `TeleportLandmarkRequest`, `TeleportLureRequest`)
/// the way a simulator does, and exits when the session closes or the grid
/// shuts down. A request that resolves nowhere is refused with the matching
/// `TeleportFailed` key, so the viewer's teleport screen never hangs.
///
/// The closed and shutdown branches are load-bearing: this task owns a
/// [`SharedSim`], and therefore the session's own `events_tx`, so the
/// broadcast it awaits can never report `Closed` on its own.
///
/// Boxed: activating a session spawns a responder, and a responder's teleport
/// activates the destination session — the explicit `dyn Future` breaks the
/// otherwise infinitely recursive future type.
pub(crate) fn run_teleport_responder(
    core: Arc<GridCore>,
    shared: SharedSim,
) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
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
            let event = match received {
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!("teleport responder missed {missed} events");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            };
            if matches!(
                event,
                ServerEvent::Disconnected | ServerEvent::LoggedOut | ServerEvent::CircuitRetired
            ) {
                break;
            }
            let Some(resolved) = resolve_request(&core, &shared, &event).await else {
                continue;
            };
            match resolved {
                Ok(request) => match teleport_session(&core, &shared, request).await {
                    // A move retires a distant source, whose `CircuitRetired`
                    // ends this loop, and demotes a neighbouring one to a child
                    // agent, which the agent may come back to and teleport from
                    // again: the responder stays. A local hop keeps this
                    // session, and so does a refusal; a timed-out move was
                    // already reported to the client as `timeout_tport`.
                    Ok(
                        TeleportOutcome::Moved(_)
                        | TeleportOutcome::Local
                        | TeleportOutcome::Refused,
                    )
                    | Err(Error::TeleportTimedOut) => {}
                    Err(error) => {
                        tracing::warn!("teleport failed: {error}");
                        let reason = match error {
                            Error::NotRootAgent => teleport_strings::INVALID_REGION_HANDOFF,
                            _ => teleport_strings::NO_HOST,
                        };
                        let refusal = Refusal::plain(0, Vec::new(), reason);
                        report_refusal(&shared, &core.teleport_policy, &refusal).await;
                    }
                },
                Err(refusal) => report_refusal(&shared, &core.teleport_policy, &refusal).await,
            }
        }
    })
}

/// Sends one teleport failure the way this grid sends them: the UDP message
/// with the bare reason, or the event-queue event with the reason and an
/// alert — `alert` when the grid gives the failure a key of its own, the
/// reason again otherwise.
fn send_failure(
    sim: &mut SimSession,
    policy: &TeleportPolicy,
    reason: &str,
    alert: Option<&AlertInfo>,
    now: std::time::Instant,
) -> Result<(), sl_proto::Error> {
    match policy.refusals {
        RefusalTransport::Udp => sim.send_teleport_failed(reason, now),
        RefusalTransport::EventQueue => {
            let repeated = AlertInfo {
                message: reason.to_owned(),
                extra_params: String::new(),
            };
            sim.enqueue_teleport_failed(reason, Some(alert.unwrap_or(&repeated)));
            Ok(())
        }
    }
}

/// Answers a refused request as this grid refuses: OpenSim with a
/// `TeleportFailed` and nothing before it, Second Life with the
/// `TeleportStart` and the progress lines it had reached, then the failure
/// over the event queue.
///
/// The event-queue failure is held behind the client's acknowledgement of the
/// last UDP line, for the reason the finish is
/// ([`TELEPORT_START_ACK_TIMEOUT`]): the two transports race, the live grid's
/// tenth of a second between them is what orders them there, and a failure
/// that overtook its own `TeleportStart` would leave the client starting a
/// teleport that had already ended.
async fn report_refusal(shared: &SharedSim, policy: &TeleportPolicy, refusal: &Refusal) {
    let narrated = if refusal.started && matches!(policy.refusals, RefusalTransport::EventQueue) {
        shared
            .with_sim(|sim| {
                let now = shared.now();
                let mut last = sim.next_outgoing_sequence();
                sim.send_teleport_start(refusal.flags, now)?;
                for line in &refusal.progress {
                    last = sim.next_outgoing_sequence();
                    sim.send_teleport_progress(line, refusal.flags, now)?;
                }
                Ok::<_, sl_proto::Error>(Some(last))
            })
            .await
    } else {
        Ok(None)
    };
    let result = match narrated {
        Ok(last) => {
            if let Some(last) = last
                && !wait_for_start_ack(shared, last).await
            {
                tracing::debug!("a refused teleport's start went unacknowledged");
            }
            shared
                .with_sim(|sim| {
                    send_failure(
                        sim,
                        policy,
                        &refusal.reason,
                        refusal.alert.as_ref(),
                        shared.now(),
                    )
                })
                .await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        tracing::warn!("reporting a refused teleport failed: {error}");
    }
}
