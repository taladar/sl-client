//! The scaffolding every embedder of [`Client`] needs around it: a login that
//! answers a multi-factor challenge ([`Client::connect_answering`]) and a run
//! loop whose channels never stall it ([`LiveSession`]).
//!
//! [`Client::run`] awaits the send of every event, diagnostic and capability
//! map onto bounded channels, so a session whose events go unread stops once a
//! channel is full — and with it stops decoding datagrams and sending what it
//! was commanded to. A driver that reads events only until the one it waits
//! for, then sends a command and waits on the *grid* to hear it, is exactly
//! that session, and a driver of several avatars that reads one of them at a
//! time stalls the others. [`LiveSession::spawn`] starts the run loop behind a
//! forwarder that drains every channel at once onto unbounded ones, so the run
//! loop never waits on whoever reads its events. A forwarder whose reader has
//! gone keeps draining and drops what it reads, so a driver that never looks
//! at its diagnostics, or stops reading events, still leaves the client
//! running.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::task::{JoinError, JoinHandle};

use crate::{
    Client, Command, Diagnostic, Error, Event, LoginFailure, LoginParams, LoginRejectKind,
    MfaChallenge,
};

/// How many challenges in a row [`Client::connect_answering`] answers before
/// it gives up on a grid that keeps asking: a code it rejects is answered with
/// a refusal, not another challenge, so a fourth challenge is a loop.
const MAX_MFA_ANSWERS: u32 = 3;

/// How many events the run loop may have in flight to the forwarder. The
/// forwarder takes each at once, so this only smooths bursts.
const EVENT_CHANNEL: usize = 256;

/// How many diagnostics the run loop may have in flight to the forwarder.
const DIAGNOSTIC_CHANNEL: usize = 64;

/// How many commands a driver may queue ahead of the run loop.
const COMMAND_CHANNEL: usize = 64;

/// How many capability maps the run loop may have in flight to the forwarder,
/// for the region and for its neighbours alike.
const CAPABILITY_CHANNEL: usize = 8;

/// A capability map: capability name → URL.
pub type CapabilityMap = HashMap<String, String>;

/// Each neighbour region's [`CapabilityMap`], by the neighbour's simulator
/// address.
pub type NeighbourCapabilityMaps = HashMap<SocketAddr, CapabilityMap>;

/// What a login does when the grid does not simply let it in: where the
/// one-time code for a multi-factor challenge comes from, and whether a
/// refusal is worth trying again. Passed to [`Client::connect_answering`].
pub trait LoginAnswers {
    /// What a failed login is reported as: the embedder's own error, which a
    /// client [`enum@Error`] converts into.
    type Error: From<Error>;

    /// A one-time code answering `challenge` — from an authenticator command,
    /// a prompt, a test fixture. The login is sent again with it and the
    /// challenge's `mfa_hash`.
    ///
    /// # Errors
    ///
    /// Whatever stopped the code from being had; the login ends with it.
    fn mfa_token(
        &mut self,
        challenge: &MfaChallenge,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send;

    /// Whether to send the same login again after the grid refused it with
    /// `failure`, classified as `kind`. Called for every refusal but the two
    /// [`accept_terms`](Self::accept_terms) answers; waiting before answering
    /// `true` is the implementation's to do. The default never retries.
    fn retry_refusal(
        &mut self,
        _kind: LoginRejectKind,
        _failure: &LoginFailure,
    ) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }

    /// Whether the user, shown what the grid held the login for, accepts it:
    /// the terms of service ([`LoginRejectKind::Tos`]) or a critical message
    /// ([`LoginRejectKind::CriticalMessage`]), whose text is
    /// `failure.message`. `true` sends the login again accepting it
    /// ([`LoginRequest::accepting`](sl_wire::LoginRequest::accepting)); `false`
    /// ends the login with the refusal.
    ///
    /// The default accepts nothing: a driver must not agree to terms its user
    /// has not been shown, so one with nobody to show them to leaves this be.
    fn accept_terms(
        &mut self,
        _kind: LoginRejectKind,
        _failure: &LoginFailure,
    ) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
}

/// The login loop behind [`Client::connect_answering`].
pub(crate) async fn connect_answering<A: LoginAnswers>(
    params: LoginParams,
    answers: &mut A,
) -> Result<Client, A::Error> {
    let LoginParams {
        login_uri,
        mut request,
    } = params;
    let mut mfa_answers: u32 = 0;
    loop {
        let params = LoginParams {
            login_uri: login_uri.clone(),
            request: request.clone(),
        };
        match Client::connect(params).await {
            Ok(client) => return Ok(client),
            Err(Error::MfaChallenge(challenge)) if mfa_answers < MAX_MFA_ANSWERS => {
                tracing::info!(
                    "multi-factor authentication required: {}",
                    challenge.message
                );
                mfa_answers = mfa_answers.saturating_add(1);
                let token = answers.mfa_token(&challenge).await?;
                request = request.with_mfa(token, challenge.mfa_hash);
            }
            Err(Error::LoginRejected { kind, failure })
                if matches!(
                    kind,
                    LoginRejectKind::Tos | LoginRejectKind::CriticalMessage
                ) =>
            {
                // A grid holding a login it was already told was accepted
                // would otherwise be asked about the same text forever.
                let already = if kind == LoginRejectKind::Tos {
                    request.agree_to_tos
                } else {
                    request.read_critical
                };
                if already || !answers.accept_terms(kind, &failure).await {
                    return Err(Error::LoginRejected { kind, failure }.into());
                }
                tracing::info!("accepted what the login was held for ({})", failure.reason);
                request = request.accepting(kind);
            }
            Err(Error::LoginRejected { kind, failure }) => {
                if !answers.retry_refusal(kind, &failure).await {
                    return Err(Error::LoginRejected { kind, failure }.into());
                }
                tracing::info!(
                    "retrying the login refused with {}: {}",
                    failure.reason,
                    failure.message
                );
            }
            Err(other) => return Err(other.into()),
        }
    }
}

/// Why a [`LiveSession`]'s run loop did not end cleanly.
#[derive(Debug, thiserror::Error)]
pub enum EndError {
    /// The run loop ended with an error.
    #[error(transparent)]
    Client(#[from] Error),
    /// The run loop's task panicked or was cancelled.
    #[error("the run loop's task failed: {0}")]
    Join(#[from] JoinError),
    /// The run loop had not ended within the time it was given once its
    /// commands closed, and was aborted.
    #[error("the run loop had not ended {} s after its commands closed, and was aborted", .0.as_secs())]
    Aborted(Duration),
}

/// A [`Client`] whose run loop is live, with everything it reports drained
/// onto channels it never waits on.
///
/// [`Client::run`] awaits the send of every event, diagnostic and capability
/// map onto bounded channels, so a session whose events go unread stops once
/// a channel is full — and with it stops decoding datagrams and sending what
/// it was commanded to. Here a forwarder drains every one of them at once, and
/// keeps draining when its reader has gone, so a driver that reads one avatar
/// of several at a time, or never looks at its diagnostics, stalls nothing.
#[derive(Debug)]
pub struct LiveSession {
    /// Every event the run loop produced, in order.
    pub events: mpsc::UnboundedReceiver<Event>,
    /// Every diagnostic the run loop produced (only when the client had
    /// [`Client::set_diagnostics`] on), in order.
    pub diagnostics: mpsc::UnboundedReceiver<Diagnostic>,
    /// Commands for the run loop. The loop ends once every sender is gone.
    pub commands: mpsc::Sender<Command>,
    /// The current region's capability map: empty until the first seed
    /// answered, replaced at every region change. A map the run loop reported
    /// before an event is in place before that event reaches
    /// [`events`](Self::events).
    pub capabilities: watch::Receiver<CapabilityMap>,
    /// Each neighbour region's capability map as its seed answered, under the
    /// same ordering as [`capabilities`](Self::capabilities).
    pub neighbour_capabilities: watch::Receiver<NeighbourCapabilityMaps>,
    /// The run loop itself.
    pub run: JoinHandle<Result<(), Error>>,
}

impl LiveSession {
    /// Starts `client`'s run loop on a task, behind the forwarder.
    ///
    /// This takes over the client's capability reporters
    /// ([`Client::set_caps_reporter`], [`Client::set_neighbour_caps_reporter`]):
    /// the maps arrive in [`capabilities`](Self::capabilities) and
    /// [`neighbour_capabilities`](Self::neighbour_capabilities) instead.
    #[must_use]
    pub fn spawn(client: Client) -> Self {
        Self::spawn_observing(client, |_event| {})
    }

    /// [`LiveSession::spawn`], with `observe` shown every event as the
    /// forwarder takes it off the run loop — whether or not anybody reads
    /// [`events`](Self::events), and for as long as the run loop lives. What
    /// a driver must know of every event (what it rezzed, where its avatar
    /// is) is kept there rather than where the driver happens to be reading.
    #[must_use]
    pub fn spawn_observing(
        mut client: Client,
        observe: impl FnMut(&Event) + Send + 'static,
    ) -> Self {
        let (event_tx, event_rx) = mpsc::channel::<Event>(EVENT_CHANNEL);
        let (diag_tx, diag_rx) = mpsc::channel::<Diagnostic>(DIAGNOSTIC_CHANNEL);
        let (commands, command_rx) = mpsc::channel::<Command>(COMMAND_CHANNEL);
        let (caps_tx, caps_rx) = mpsc::channel::<CapabilityMap>(CAPABILITY_CHANNEL);
        let (neighbour_tx, neighbour_rx) =
            mpsc::channel::<(SocketAddr, CapabilityMap)>(CAPABILITY_CHANNEL);
        client.set_caps_reporter(caps_tx);
        client.set_neighbour_caps_reporter(neighbour_tx);
        let (events_tx, events) = mpsc::unbounded_channel();
        let (diagnostics_tx, diagnostics) = mpsc::unbounded_channel();
        let (capabilities_tx, capabilities) = watch::channel(CapabilityMap::new());
        let (neighbours_tx, neighbour_capabilities) =
            watch::channel(NeighbourCapabilityMaps::new());
        drop(tokio::spawn(forward(
            Inbound {
                events: event_rx,
                diagnostics: diag_rx,
                capabilities: caps_rx,
                neighbour_capabilities: neighbour_rx,
            },
            Outbound {
                events: events_tx,
                diagnostics: diagnostics_tx,
                capabilities: capabilities_tx,
                neighbour_capabilities: neighbours_tx,
            },
            observe,
        )));
        let run = tokio::spawn(client.run(event_tx, diag_tx, command_rx));
        Self {
            events,
            diagnostics,
            commands,
            capabilities,
            neighbour_capabilities,
            run,
        }
    }

    /// The current region's URL for capability `name`, or `None` before the
    /// seed answered or where the region does not grant it.
    #[must_use]
    pub fn capability(&self, name: &str) -> Option<String> {
        self.capabilities.borrow().get(name).cloned()
    }

    /// Closes the commands and waits for the run loop to end, for at most
    /// `grace`; a run loop that has not ended by then is aborted. Send
    /// [`Command::Logout`] first for a logout, or this only waits for the
    /// circuit to time out.
    ///
    /// # Errors
    ///
    /// Returns an [`EndError`] when the run loop failed, panicked, or had to
    /// be aborted.
    pub async fn end_within(self, grace: Duration) -> Result<(), EndError> {
        drop(self.commands);
        let mut run = self.run;
        match tokio::time::timeout(grace, &mut run).await {
            Ok(ended) => Ok(ended??),
            Err(_elapsed) => {
                run.abort();
                Err(EndError::Aborted(grace))
            }
        }
    }

    /// Closes the commands and waits for the run loop to end, however long it
    /// takes.
    ///
    /// # Errors
    ///
    /// Returns an [`EndError`] when the run loop failed or panicked.
    pub async fn end(self) -> Result<(), EndError> {
        drop(self.commands);
        Ok(self.run.await??)
    }

    /// Asks the grid to log the agent out: sends [`Command::Logout`] and waits
    /// up to `grace` for [`Event::LoggedOut`], discarding every event before
    /// it. Whether it came is the answer; either way the run loop is still to
    /// be ended, with [`LiveSession::end_within`] or [`LiveSession::end`].
    pub async fn log_out(&mut self, grace: Duration) -> bool {
        // A full command channel is a run loop that has stopped reading it.
        let _sent = tokio::time::timeout(grace, self.commands.send(Command::Logout)).await;
        tokio::time::timeout(grace, async {
            while let Some(event) = self.events.recv().await {
                if matches!(event, Event::LoggedOut) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false)
    }

    /// Drops the connection without logging out, as a viewer that crashed or
    /// lost its network does: the run loop is aborted, so no
    /// `LogoutRequest` goes out and the grid has to notice on its own.
    ///
    /// # Errors
    ///
    /// Returns an [`EndError`] when the run loop had already ended with an
    /// error or panicked.
    pub async fn vanish(self) -> Result<(), EndError> {
        self.run.abort();
        match self.run.await {
            Ok(ended) => Ok(ended?),
            Err(join) if join.is_cancelled() => Ok(()),
            Err(join) => Err(EndError::Join(join)),
        }
    }
}

/// The run loop's ends of what it reports.
struct Inbound {
    /// Its bounded event channel.
    events: mpsc::Receiver<Event>,
    /// Its bounded diagnostic channel.
    diagnostics: mpsc::Receiver<Diagnostic>,
    /// The region's capability map, at startup and after each region change.
    capabilities: mpsc::Receiver<CapabilityMap>,
    /// Each neighbour region's capability map, as its seed answers.
    neighbour_capabilities: mpsc::Receiver<(SocketAddr, CapabilityMap)>,
}

/// Where the forwarder hands on what the run loop reported.
struct Outbound {
    /// The driver's unbounded event channel.
    events: mpsc::UnboundedSender<Event>,
    /// The driver's unbounded diagnostic channel.
    diagnostics: mpsc::UnboundedSender<Diagnostic>,
    /// The current region's map.
    capabilities: watch::Sender<CapabilityMap>,
    /// The neighbours' maps.
    neighbour_capabilities: watch::Sender<NeighbourCapabilityMaps>,
}

/// Drains everything the run loop reports until it has dropped every sender,
/// installing each capability map **before** forwarding any event the run loop
/// sent after it.
///
/// **One task, biased towards the maps, because the order is the point.** The
/// run loop hands over the region's map before it releases
/// `CompleteAgentMovement`, so every event of the arrival comes after it. Were
/// the map installed by a task of its own, nothing would order that task's
/// write against the event forwarder's: a driver could take
/// `RegionHandshakeComplete` off its channel, ask for `ViewerAsset`, and find
/// the map still empty because the other task had not been scheduled yet — a
/// failure that needs a loaded machine to show. Polling the map channels first
/// on every turn means a map sent before an event is installed before that
/// event is forwarded.
async fn forward(inbound: Inbound, outbound: Outbound, mut observe: impl FnMut(&Event) + Send) {
    let Inbound {
        events: mut event_rx,
        diagnostics: mut diag_rx,
        capabilities: mut caps_rx,
        neighbour_capabilities: mut neighbour_rx,
    } = inbound;
    loop {
        // A reader that has gone is no reason to stop draining: the run loop
        // would stall on the full channel otherwise.
        tokio::select! {
            biased;
            Some(map) = caps_rx.recv() => {
                let _previous = outbound.capabilities.send_replace(map);
            }
            Some((sim, map)) = neighbour_rx.recv() => {
                outbound.neighbour_capabilities.send_modify(|maps| {
                    let _previous = maps.insert(sim, map);
                });
            }
            Some(event) = event_rx.recv() => {
                observe(&event);
                let _unread = outbound.events.send(event);
            }
            Some(diagnostic) = diag_rx.recv() => {
                tracing::debug!("diagnostic: {diagnostic:?}");
                let _unread = outbound.diagnostics.send(diagnostic);
            }
            else => break,
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a failed expectation is the intended failure signal in a unit test"
    )]

    use super::{CapabilityMap, Inbound, NeighbourCapabilityMaps, Outbound, forward};
    use crate::Event;
    use pretty_assertions::assert_eq;
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::{mpsc, watch};

    /// The forwarder's two ends, with the run loop's senders and the driver's
    /// receivers handed back.
    struct Rig {
        /// The run loop's event sender.
        events: mpsc::Sender<Event>,
        /// The run loop's region-map sender.
        capabilities: mpsc::Sender<CapabilityMap>,
        /// The run loop's neighbour-map sender.
        neighbours: mpsc::Sender<(SocketAddr, CapabilityMap)>,
        /// The driver's events.
        driver_events: mpsc::UnboundedReceiver<Event>,
        /// The driver's region map.
        driver_capabilities: watch::Receiver<CapabilityMap>,
        /// The driver's neighbour maps.
        driver_neighbours: watch::Receiver<NeighbourCapabilityMaps>,
        /// Every event the observer was shown.
        observed: Arc<Mutex<Vec<String>>>,
        /// The forwarder.
        task: tokio::task::JoinHandle<()>,
    }

    /// A forwarder between fresh channels, with an observer noting each event.
    fn rig() -> Rig {
        let (events, event_rx) = mpsc::channel(8);
        let (_diagnostics, diag_rx) = mpsc::channel(8);
        let (capabilities, caps_rx) = mpsc::channel(8);
        let (neighbours, neighbour_rx) = mpsc::channel(8);
        let (events_tx, driver_events) = mpsc::unbounded_channel();
        let (diagnostics_tx, _driver_diagnostics) = mpsc::unbounded_channel();
        let (capabilities_tx, driver_capabilities) = watch::channel(CapabilityMap::new());
        let (neighbours_tx, driver_neighbours) = watch::channel(NeighbourCapabilityMaps::new());
        let observed = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&observed);
        let task = tokio::spawn(forward(
            Inbound {
                events: event_rx,
                diagnostics: diag_rx,
                capabilities: caps_rx,
                neighbour_capabilities: neighbour_rx,
            },
            Outbound {
                events: events_tx,
                diagnostics: diagnostics_tx,
                capabilities: capabilities_tx,
                neighbour_capabilities: neighbours_tx,
            },
            move |event: &Event| {
                seen.lock()
                    .expect("the observer's log is not poisoned")
                    .push(format!("{event:?}"));
            },
        ));
        Rig {
            events,
            capabilities,
            neighbours,
            driver_events,
            driver_capabilities,
            driver_neighbours,
            observed,
            task,
        }
    }

    /// A map the run loop reported before an event is in place by the time
    /// the driver reads that event, the region's and a neighbour's alike.
    #[tokio::test]
    async fn a_map_reported_before_an_event_is_in_place_when_it_is_read() {
        let mut rig = rig();
        let sim = SocketAddr::from(([127, 0, 0, 1], 13_001));
        let map = CapabilityMap::from([("ViewerAsset".to_owned(), "http://a/".to_owned())]);
        // Everything is queued before the forwarder runs, so only its bias
        // decides which it takes first.
        rig.events
            .send(Event::RegionHandshakeComplete)
            .await
            .expect("the forwarder holds the event channel");
        rig.capabilities
            .send(map.clone())
            .await
            .expect("the forwarder holds the map channel");
        rig.neighbours
            .send((sim, map.clone()))
            .await
            .expect("the forwarder holds the neighbour channel");

        let event = rig.driver_events.recv().await.expect("the event arrives");
        assert!(matches!(event, Event::RegionHandshakeComplete));
        assert_eq!(*rig.driver_capabilities.borrow(), map);
        assert_eq!(rig.driver_neighbours.borrow().get(&sim), Some(&map));
    }

    /// A later region map replaces the earlier one rather than merging into
    /// it, and a neighbour's map stays beside it.
    #[tokio::test]
    async fn a_region_change_replaces_the_map() {
        let mut rig = rig();
        let sim = SocketAddr::from(([127, 0, 0, 1], 13_002));
        let old = CapabilityMap::from([("GetTexture".to_owned(), "http://old/".to_owned())]);
        let new = CapabilityMap::from([("ViewerAsset".to_owned(), "http://new/".to_owned())]);
        let neighbour = CapabilityMap::from([("ObjectMedia".to_owned(), "http://n/".to_owned())]);
        rig.capabilities
            .send(old)
            .await
            .expect("the forwarder holds the map channel");
        rig.neighbours
            .send((sim, neighbour.clone()))
            .await
            .expect("the forwarder holds the neighbour channel");
        rig.capabilities
            .send(new.clone())
            .await
            .expect("the forwarder holds the map channel");
        rig.events
            .send(Event::RegionHandshakeComplete)
            .await
            .expect("the forwarder holds the event channel");

        let _event = rig.driver_events.recv().await.expect("the event arrives");
        assert_eq!(*rig.driver_capabilities.borrow(), new);
        assert_eq!(
            *rig.driver_neighbours.borrow(),
            NeighbourCapabilityMaps::from([(sim, neighbour)])
        );
    }

    /// Map channels that have closed neither end nor spin the forwarder while
    /// events still come.
    #[tokio::test]
    async fn closed_map_channels_leave_the_events_flowing() {
        let Rig {
            events,
            capabilities,
            neighbours,
            mut driver_events,
            task,
            ..
        } = rig();
        drop((capabilities, neighbours));
        for _ in 0..3_u8 {
            events
                .send(Event::RegionHandshakeComplete)
                .await
                .expect("the forwarder holds the event channel");
            let _event = tokio::time::timeout(Duration::from_secs(5), driver_events.recv())
                .await
                .expect("the event is forwarded")
                .expect("the forwarder has not ended");
        }
        drop(events);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("the forwarder ends with the run loop's channels")
            .expect("the forwarder ends without panicking");
    }

    /// A driver that has dropped its events still has every event shown to
    /// the observer, and the forwarder ends only once the run loop's senders
    /// are gone.
    #[tokio::test]
    async fn an_unread_session_keeps_draining_until_the_run_loop_ends() {
        let Rig {
            events,
            capabilities,
            neighbours,
            driver_events,
            observed,
            task,
            ..
        } = rig();
        drop(driver_events);
        // More than the bounded channel holds: a forwarder that stopped
        // draining would leave these sends waiting.
        for _ in 0..32 {
            events
                .send(Event::LoggedOut)
                .await
                .expect("the forwarder keeps the event channel drained");
        }
        drop((events, capabilities, neighbours));
        task.await.expect("the forwarder ends without panicking");
        assert_eq!(
            observed
                .lock()
                .expect("the observer's log is not poisoned")
                .len(),
            32
        );
    }
}
