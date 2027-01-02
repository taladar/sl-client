//! End-to-end tests: the real `sl-client-tokio` stack — login POST, UDP
//! circuit, seed fetch, event-queue long-poll — against the fake grid.

#[cfg(test)]
mod test {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_tokio::Permissions;
    use sl_client_tokio::{
        Arrival, ChatChannel, ChatType, Client, Command, Event, ExperienceKey,
        ExperiencePermission, LiveSession, LoginParams, LoginRequest, StartLocation,
        VoiceProvisionRequest,
    };
    use sl_fake_grid::{
        AccountConfig, FakeAgent, FakeGrid, FakeGridBuilder, ImitatedGrid, RegionConfig,
    };
    use sl_proto::{ServerEvent, VoiceChannelUri};
    use sl_types::lsl::Vector;
    use sl_types::map::RegionCoordinates;
    use tokio::sync::mpsc;

    /// A boxed error for terse test signatures.
    type TestError = Box<dyn std::error::Error>;

    /// How long any single wait in these tests may take.
    const WAIT: Duration = Duration::from_secs(10);

    /// When a wait for one thing among other events gives up: three `WAIT`s
    /// from now, however many of those others arrive meanwhile.
    fn whole_wait() -> tokio::time::Instant {
        let now = tokio::time::Instant::now();
        now.checked_add(WAIT.saturating_mul(3)).unwrap_or(now)
    }

    /// Starts a grid, connects the real client, and returns both plus the
    /// grid-side agent handle.
    async fn connect() -> Result<(FakeGrid, Client, FakeAgent), TestError> {
        connect_to(vec![RegionConfig::default()]).await
    }

    /// [`connect`] against a grid serving `regions` (the first is the start
    /// region).
    async fn connect_to(
        regions: Vec<RegionConfig>,
    ) -> Result<(FakeGrid, Client, FakeAgent), TestError> {
        connect_configured(regions, None, ImitatedGrid::default()).await
    }

    /// [`connect_to`], optionally shortening how long the grid waits for a
    /// client to complete its movement into a handover destination — what a
    /// test of the **failure** path needs, since the real budget is tens of
    /// seconds — and naming the live grid this one imitates, for the tests
    /// that are about the divergence itself.
    async fn connect_configured(
        regions: Vec<RegionConfig>,
        handover_timeout: Option<Duration>,
        imitates: ImitatedGrid,
    ) -> Result<(FakeGrid, Client, FakeAgent), TestError> {
        connect_as(
            AccountConfig::new("Test", "User", "password"),
            regions,
            handover_timeout,
            imitates,
        )
        .await
    }

    /// [`connect_configured`] as `account`, which must be called Test User
    /// with the password `password`.
    async fn connect_as(
        account: AccountConfig,
        regions: Vec<RegionConfig>,
        handover_timeout: Option<Duration>,
        imitates: ImitatedGrid,
    ) -> Result<(FakeGrid, Client, FakeAgent), TestError> {
        let mut builder = FakeGridBuilder::new()
            .account(account)
            .imitates(imitates)
            .event_queue_hold(Duration::from_secs(2));
        if let Some(timeout) = handover_timeout {
            builder = builder.handover_timeout(timeout);
        }
        for region in regions {
            builder = builder.region(region);
        }
        let grid = builder.start().await?;
        let mut logins = grid.logins();
        let request = LoginRequest::new(
            "Test",
            "User",
            "password",
            StartLocation::Last,
            "sl-fake-grid-e2e",
            "0.0",
        );
        let client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request,
        })
        .await?;
        let notice = tokio::time::timeout(WAIT, logins.recv()).await??;
        let agent = grid.agent(&notice).await.ok_or("no live session")?;
        Ok((grid, client, agent))
    }

    /// Logs Test User in at `start` on a fresh grid serving the stock region,
    /// and returns where the grid placed the arriving avatar, with the
    /// stock region for reference.
    async fn login_lands_at(
        start: impl FnOnce(&RegionConfig) -> StartLocation,
    ) -> Result<(RegionCoordinates, RegionConfig), TestError> {
        let region = RegionConfig::default();
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("Test", "User", "password"))
            .region(region.clone())
            .start()
            .await?;
        let mut logins = grid.logins();
        let request = LoginRequest::new(
            "Test",
            "User",
            "password",
            start(&region),
            "sl-fake-grid-e2e",
            "0.0",
        );
        let _client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request,
        })
        .await?;
        let notice = tokio::time::timeout(WAIT, logins.recv()).await??;
        let agent = grid.agent(&notice).await.ok_or("no live session")?;
        let landed = agent.with_sim(|sim| sim.arrival_position().position).await;
        Ok((landed, region))
    }

    /// A login that names a spot (`uri:Region&x&y&z`) lands there, as on
    /// both live grids, standing on the ground: a spot below it is lifted
    /// onto it, and one above it set down on it.
    #[tokio::test]
    async fn a_login_naming_a_spot_lands_on_it() -> Result<(), TestError> {
        for height in [0.0, 80.0] {
            let (landed, region) = login_lands_at(|region| {
                StartLocation::region(
                    region.name.clone(),
                    RegionCoordinates::new(60.0, 70.0, height),
                )
            })
            .await?;
            let ground =
                region.terrain.height_at(60.0, 70.0) + sl_fake_grid::AVATAR_CENTRE_ABOVE_GROUND_M;
            assert_eq!(
                (landed.x(), landed.y(), landed.z()),
                (60.0, 70.0, ground),
                "a login naming height {height} lands at the named spot, on the ground"
            );
        }
        Ok(())
    }

    /// A login naming a region the grid does not serve lands in the
    /// account's start region, at its centre.
    #[tokio::test]
    async fn a_login_naming_an_unknown_region_lands_at_the_start() -> Result<(), TestError> {
        let (landed, _region) = login_lands_at(|_region| {
            StartLocation::region("Nowhere At All", RegionCoordinates::new(60.0, 70.0, 40.0))
        })
        .await?;
        assert_eq!(
            (landed.x(), landed.y()),
            (128.0, 128.0),
            "the avatar lands at the start region's centre"
        );
        Ok(())
    }

    /// A grid told to hold every datagram back is as far away as it says: the
    /// client's own ping round trip comes out at twice the one-way latency,
    /// where a stock grid answers in well under a millisecond.
    #[tokio::test]
    async fn an_injected_latency_is_the_round_trip_the_client_measures() -> Result<(), TestError> {
        let one_way = Duration::from_millis(40);
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("Test", "User", "password"))
            .region(RegionConfig::default())
            .event_queue_hold(Duration::from_secs(2))
            .link_latency(one_way)
            .start()
            .await?;
        let client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request: LoginRequest::new(
                "Test",
                "User",
                "password",
                StartLocation::Last,
                "sl-fake-grid-e2e",
                "0.0",
            ),
        })
        .await?;
        let LiveSession {
            events: mut event_rx,
            commands: _command_tx,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        let rtt = tokio::time::timeout(WAIT, async {
            loop {
                match event_rx.recv().await {
                    Some(Event::Ping {
                        child: false, rtt, ..
                    }) => break Some(rtt),
                    Some(_other) => {}
                    None => break None,
                }
            }
        })
        .await?
        .ok_or("the client's event stream ended before a ping came back")?;
        run.abort();
        assert!(
            rtt >= one_way.saturating_mul(2),
            "a ping across an 80 ms round trip came back in {rtt:?}"
        );
        assert!(
            rtt < Duration::from_millis(500),
            "a ping across an 80 ms round trip took {rtt:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn full_stack_login_chat_and_event_queue() -> Result<(), TestError> {
        let (grid, client, agent) = connect().await?;
        let expected_agent = agent.agent_id();
        assert_eq!(client.agent_id(), Some(expected_agent));
        // The login response advertises the grid itself as the tile server.
        assert_eq!(client.map_server_url(), Some(&grid.login_uri()));

        let server_events = agent.events();
        let LiveSession {
            events: mut event_rx,
            commands: command_tx,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        // The circuit comes up: the grid sees the arrival, the client sees the
        // region handshake and the scenario's greeting line.
        let mut greeted = false;
        let mut handshaken = false;
        let mut features_seen = false;
        // One deadline for the whole wait: a timeout on each event is
        // never reached on a stream that keeps sending something else.
        let deadline = whole_wait();
        while !(greeted && handshaken && features_seen) {
            let event = tokio::time::timeout_at(deadline, event_rx.recv())
                .await?
                .ok_or("client event stream ended early")?;
            match event {
                Event::RegionHandshakeComplete | Event::RegionChanged { .. } => handshaken = true,
                Event::ChatReceived(message)
                    if message.message.contains("Welcome to the fake grid") =>
                {
                    greeted = true;
                }
                // The stock grid imitates Second Life, whose SimulatorFeatures
                // has no `OpenSimExtras` key at all — and does name its voice
                // backend. Fetched over real CAPS. The tile server the extras
                // would have carried arrived in the login response instead
                // (asserted above); the OpenSim-flavoured shape is
                // `an_opensim_flavoured_grid_introduces_itself_as_opensim`.
                Event::SimulatorFeatures(features) => {
                    assert_eq!(features.open_sim_extras, None);
                    assert_eq!(features.voice_server_type.as_deref(), Some("webrtc"));
                    features_seen = true;
                }
                _other => {}
            }
        }

        // Client chat reaches the grid side as a decoded ServerEvent.
        command_tx
            .send(Command::Chat {
                message: "hello grid".to_owned(),
                chat_type: ChatType::Normal,
                channel: ChatChannel(0),
            })
            .await?;
        let mut events = server_events;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, events.recv()).await??;
            if let ServerEvent::Chat { message, .. } = &event
                && message == "hello grid"
            {
                break;
            }
        }

        // A CAPS event enqueued grid-side arrives through the real long-poll.
        agent
            .with_sim(|sim| {
                sim.enqueue_display_name_update(&sl_proto::DisplayNameUpdate {
                    old_display_name: "Test User".to_owned(),
                    name: sl_wire::DisplayName {
                        id: expected_agent,
                        username: "test.user".to_owned(),
                        display_name: "Test Resident".to_owned(),
                        legacy_first_name: "Test".to_owned(),
                        legacy_last_name: "User".to_owned(),
                        is_display_name_default: false,
                        ..sl_wire::DisplayName::default()
                    },
                });
            })
            .await;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, event_rx.recv())
                .await?
                .ok_or("client event stream ended early")?;
            if let Event::DisplayNameUpdate(_) = event {
                break;
            }
        }

        drop(command_tx);
        run.abort();
        Ok(())
    }

    /// A connected client whose run loop is live and whose circuit has
    /// completed the region handshake.
    struct Running {
        /// The grid (dropping it shuts everything down).
        _grid: FakeGrid,
        /// The grid-side handle onto the session.
        agent: FakeAgent,
        /// The client's root circuit id (for scoped ids).
        circuit: sl_client_tokio::CircuitId,
        /// The client event stream.
        events: mpsc::UnboundedReceiver<Event>,
        /// The client command channel.
        commands: mpsc::Sender<Command>,
        /// The run-loop task (aborted on teardown).
        run: tokio::task::JoinHandle<Result<(), sl_client_tokio::Error>>,
        /// The region name the `RegionHandshake` carried (it precedes
        /// `RegionHandshakeComplete`, so `start` captures it).
        region_name: Option<String>,
        /// The login's `agent_appearance_service`, where a central-baking
        /// grid serves its bakes.
        appearance_service: Option<url::Url>,
    }

    impl Drop for Running {
        fn drop(&mut self) {
            self.run.abort();
        }
    }

    /// Connects, starts the run loop, and waits for the region handshake.
    async fn start() -> Result<Running, TestError> {
        start_in(vec![RegionConfig::default()]).await
    }

    /// [`start`] against a grid serving `regions`.
    async fn start_in(regions: Vec<RegionConfig>) -> Result<Running, TestError> {
        start_configured(regions, None, ImitatedGrid::default()).await
    }

    /// [`start_in`] with the handover arrival budget and imitated grid of
    /// [`connect_configured`].
    async fn start_configured(
        regions: Vec<RegionConfig>,
        handover_timeout: Option<Duration>,
        imitates: ImitatedGrid,
    ) -> Result<Running, TestError> {
        start_as(
            AccountConfig::new("Test", "User", "password"),
            regions,
            imitates,
            handover_timeout,
        )
        .await
    }

    /// [`start_configured`] as `account` (see [`connect_as`]).
    async fn start_as(
        account: AccountConfig,
        regions: Vec<RegionConfig>,
        imitates: ImitatedGrid,
        handover_timeout: Option<Duration>,
    ) -> Result<Running, TestError> {
        let (grid, client, agent) =
            connect_as(account, regions, handover_timeout, imitates).await?;
        let circuit = client.root_circuit_id().ok_or("no root circuit")?;
        let appearance_service = client
            .login_success()
            .and_then(|success| success.agent_appearance_service.clone());
        let LiveSession {
            events: event_rx,
            commands: command_tx,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);
        let mut running = Running {
            _grid: grid,
            agent,
            circuit,
            events: event_rx,
            commands: command_tx,
            run,
            region_name: None,
            appearance_service,
        };
        let mut region_name = None;
        running
            .wait_for(|event| match event {
                Event::RegionInfoHandshake(identity) => {
                    region_name = identity.sim_name.as_ref().map(ToString::to_string);
                    None
                }
                Event::RegionHandshakeComplete | Event::RegionChanged { .. } => Some(()),
                _ => None,
            })
            .await?;
        running.region_name = region_name;
        Ok(running)
    }

    impl Running {
        /// Receives client events until `pick` returns a value, for three
        /// `WAIT`s at the longest (see [`wait_on`]).
        async fn wait_for<T>(
            &mut self,
            pick: impl FnMut(&Event) -> Option<T>,
        ) -> Result<T, TestError> {
            wait_on(&mut self.events, pick).await
        }

        /// Receives client events until `pick` answers `true`, with **one**
        /// deadline for the whole wait and a dump of what did arrive when it
        /// expires.
        ///
        /// A timeout on each event would never be reached: a session that
        /// keeps chattering — pings, coarse locations, the agent's own
        /// updates, the wind every second — would keep a wait for something
        /// that will never arrive alive indefinitely.
        ///
        /// **A wait consumes what it reads.** Anything that arrived before it
        /// started, or that it stepped over on the way to what it was looking
        /// for, is gone. So a test that wants several things must ask for them
        /// in **one** wait, accumulating as they arrive, rather than waiting
        /// for each in turn: the wire order of independent messages is not
        /// something a test may assume — a real link reorders, and even here a
        /// second wait for something the first already stepped past hangs until
        /// the deadline. Waiting for one thing *after an action that causes it*
        /// is the case where sequencing is safe.
        async fn wait_until(
            &mut self,
            what: &str,
            mut pick: impl FnMut(&Event) -> bool,
        ) -> Result<(), TestError> {
            let mut seen: Vec<String> = Vec::new();
            let events = &mut self.events;
            let waited = tokio::time::timeout(WAIT, async {
                loop {
                    let Some(event) = events.recv().await else {
                        return Err::<(), TestError>("client event stream ended early".into());
                    };
                    seen.push(format!("{event:?}").chars().take(140).collect());
                    if pick(&event) {
                        return Ok(());
                    }
                }
            })
            .await;
            match waited {
                Ok(inner) => inner,
                Err(_elapsed) => {
                    let tail: Vec<&String> = seen.iter().rev().take(24).collect();
                    Err(format!("timed out waiting for {what}; last events: {tail:#?}").into())
                }
            }
        }
    }

    /// Receives events from `events` until `pick` returns a value (the
    /// field-level form, for borrowing the grid alongside), for three `WAIT`s
    /// at the longest however many other events arrive meanwhile.
    async fn wait_on<T>(
        events: &mut mpsc::UnboundedReceiver<Event>,
        mut pick: impl FnMut(&Event) -> Option<T>,
    ) -> Result<T, TestError> {
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, events.recv())
                .await?
                .ok_or("client event stream ended early")?;
            if let Some(value) = pick(&event) {
                return Ok(value);
            }
        }
    }

    /// Waits for the item a take just filed, **whichever way this grid
    /// announces one**: the legacy UDP `UpdateCreateInventoryItem`, as both
    /// flavours do, or a `BulkUpdateInventory` over the event queue on a grid
    /// built to (`sl_fake_grid::InventoryAnnouncement`).
    ///
    /// Waiting for only the first is how these tests failed when the flavour
    /// started deciding it. That is the same trap a viewer that only listens
    /// for the legacy message falls into, which is the whole point of the
    /// switch.
    async fn wait_for_taken_item(
        events: &mut mpsc::UnboundedReceiver<Event>,
    ) -> Result<sl_client_tokio::InventoryItem, TestError> {
        wait_on(events, |event| match event {
            Event::InventoryItemCreated { item, .. }
                if i32::from(item.item_type) == sl_proto::AssetType::Object.to_code() =>
            {
                Some(item.clone())
            }
            Event::InventoryBulkUpdate { items, .. } => items
                .iter()
                .find(|item| i32::from(item.item_type) == sl_proto::AssetType::Object.to_code())
                .cloned(),
            _ => None,
        })
        .await
    }

    #[tokio::test]
    async fn arrival_world_burst_reaches_client() -> Result<(), TestError> {
        let mut running = start().await?;
        let agent_id = running.agent.agent_id();

        // The stock world burst: own avatar, the overlay (four chunks), the
        // region-wide parcel, and the scripted object as a visible box.
        let mut avatar_seen = false;
        let mut box_seen = false;
        let mut overlay_chunks = 0_usize;
        let mut parcel = None;
        // The handshake goes out on `UseCircuitCode`, so the client (which
        // drops one arriving after its movement completed) decoded the
        // region's identity before the movement completed.
        assert_eq!(running.region_name.as_deref(), Some("Fake Region"));
        while !(avatar_seen && box_seen && overlay_chunks >= 4 && parcel.is_some()) {
            running
                .wait_for(|event| {
                    match event {
                        Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                            if object.full_id.uuid() == agent_id.uuid() =>
                        {
                            avatar_seen = true;
                        }
                        Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                            if object.full_id
                                == sl_fake_grid::scenario::stock_scripted_object() =>
                        {
                            assert_eq!(
                                object.local_id,
                                sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID
                            );
                            assert_eq!(
                                object.motion.position,
                                sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_POSITION
                            );
                            box_seen = true;
                        }
                        Event::ParcelOverlay(_) => {
                            overlay_chunks = overlay_chunks.saturating_add(1);
                        }
                        Event::ParcelProperties(info) => parcel = Some((**info).clone()),
                        _other => {}
                    }
                    Some(())
                })
                .await?;
        }
        let parcel = parcel.ok_or("no parcel")?;
        assert_eq!(parcel.name, sl_fake_grid::scenario::STOCK_PARCEL_NAME);
        assert_eq!(
            parcel.local_id,
            sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID
        );
        assert!(parcel.allow_fly());

        // A rectangle request is answered from the same fixture, echoing the
        // sequence id; a refetch re-sends the box.
        running
            .commands
            .send(Command::RequestParcelProperties {
                west: 10.0,
                south: 10.0,
                east: 11.0,
                north: 11.0,
                sequence_id: -50_000,
                snap_selection: false,
            })
            .await?;
        let echoed = running
            .wait_for(|event| match event {
                Event::ParcelProperties(info) if info.sequence_id == -50_000 => {
                    Some(info.name.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(echoed, sl_fake_grid::scenario::STOCK_PARCEL_NAME);

        let circuit = running.circuit;
        running
            .commands
            .send(Command::RequestObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    circuit,
                    sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                )],
            })
            .await?;
        running
            .wait_for(|event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                    if object.full_id == sl_fake_grid::scenario::stock_scripted_object() =>
                {
                    Some(())
                }
                _ => None,
            })
            .await?;
        Ok(())
    }

    /// **A command that fails to send costs that command, not the login.**
    ///
    /// A request naming a region the session has no circuit to cannot be sent;
    /// the run loop used to return that error and end the whole session. Now
    /// it reports the failure, naming the command, and keeps going — as the
    /// Bevy driver does — so the chat sent after it still reaches the grid.
    #[tokio::test]
    async fn a_command_that_fails_to_send_is_reported_and_the_session_carries_on()
    -> Result<(), TestError> {
        let mut running = start().await?;
        let mut server_events = running.agent.events();
        running
            .commands
            .send(Command::RequestObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    sl_client_tokio::CircuitId::new(9_999),
                    sl_client_tokio::RegionLocalObjectId(1),
                )],
            })
            .await?;
        let failed = running
            .wait_for(|event| match event {
                Event::CommandFailed { command, reason } => Some((command.clone(), reason.clone())),
                _ => None,
            })
            .await?;
        assert_eq!(failed.0, "RequestObjects");
        assert!(!failed.1.is_empty());

        running
            .commands
            .send(Command::Chat {
                message: "still here".to_owned(),
                chat_type: ChatType::Normal,
                channel: ChatChannel(0),
            })
            .await?;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, server_events.recv()).await??;
            if let ServerEvent::Chat { message, .. } = &event
                && message == "still here"
            {
                break;
            }
        }
        assert!(!running.run.is_finished(), "the run loop ended");
        Ok(())
    }

    /// **A parcel's object-owner tally comes back whole, from the scene.**
    ///
    /// Over the event queue, as a region with one answers it: the event says it
    /// is the entire tally (so a viewer asking about several parcels can end
    /// its turn on it rather than waiting out a deadline) and names the circuit
    /// it came in on, the only thing that ties a reply naming no parcel to its
    /// question. A parcel with nothing on it is still answered.
    #[tokio::test]
    async fn a_parcel_object_owner_tally_comes_back_whole() -> Result<(), TestError> {
        let mut running = start().await?;
        let circuit = running.circuit;
        running
            .commands
            .send(Command::RequestParcelObjectOwners {
                local_id: sl_client_tokio::ScopedParcelId::new(
                    circuit,
                    sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID,
                ),
            })
            .await?;
        let (answered_on, part, owners) = running
            .wait_for(|event| match event {
                Event::ParcelObjectOwners {
                    circuit,
                    part,
                    owners,
                } => Some((*circuit, *part, owners.clone())),
                _ => None,
            })
            .await?;
        assert_eq!(answered_on, circuit);
        assert_eq!(part, sl_client_tokio::ParcelObjectOwnersPart::Complete);
        // The stock scene's one object: a single-prim box, owned by the
        // fixture creator who owns its task inventory too.
        let tally: Vec<(sl_client_tokio::OwnerKey, i32)> =
            owners.iter().map(|row| (row.owner, row.count)).collect();
        assert_eq!(
            tally,
            vec![(sl_fake_grid::scenario::stock_script_item().owner, 1)]
        );

        // A parcel that is not there has nothing on it, and says so.
        running
            .commands
            .send(Command::RequestParcelObjectOwners {
                local_id: sl_client_tokio::ScopedParcelId::new(
                    circuit,
                    sl_client_tokio::RegionLocalParcelId(99),
                ),
            })
            .await?;
        let empty = running
            .wait_for(|event| match event {
                Event::ParcelObjectOwners { owners, .. } => Some(owners.is_empty()),
                _ => None,
            })
            .await?;
        assert!(
            empty,
            "an empty parcel was answered with somebody's objects"
        );
        Ok(())
    }

    /// **A top-objects report has rows in it, and the return the report's own
    /// actions send finds them.**
    ///
    /// The whole protocol surface of the Top Scripts / Top Colliders windows
    /// with no grid, no scripts and no viewer: the report itself (over the
    /// event queue, which is where a region with one answers this), its
    /// `DataExtended` half, the region-side name filter, and the region-wide
    /// return the window sends — `LocalID = -1` with an explicit task-id list,
    /// which a grid matching only by parcel would accept and silently ignore.
    #[tokio::test]
    async fn a_top_objects_report_lists_the_scene_and_a_return_finds_it() -> Result<(), TestError> {
        let mut running = start().await?;
        let circuit = running.circuit;
        let whole_region =
            sl_client_tokio::ScopedParcelId::new(circuit, sl_client_tokio::RegionLocalParcelId(0));

        // The stock scene's one scripted object, scored by what the fixture
        // says it costs.
        running
            .commands
            .send(Command::RequestLandStat {
                report_type: sl_client_tokio::LandStatReportType::TopScripts,
                request_flags: 0,
                filter: String::new(),
                parcel_local_id: whole_region,
            })
            .await?;
        let items = running
            .wait_for(|event| match event {
                Event::LandStatReply {
                    report_type: sl_client_tokio::LandStatReportType::TopScripts,
                    items,
                    ..
                } => Some(items.clone()),
                _ => None,
            })
            .await?;
        let row = items.first().ok_or("the report named no object")?;
        assert_eq!(items.len(), 1);
        assert_eq!(row.task_id, sl_fake_grid::scenario::stock_scripted_object());
        assert_eq!(
            row.score,
            sl_client_tokio::LandStatScore::ScriptTime(sl_fake_grid::scenario::STOCK_SCRIPT_TIME)
        );
        // The `DataExtended` half the event-queue form carries — the four
        // columns a viewer draws from it.
        let extended = row
            .extended
            .as_ref()
            .ok_or("the row carried no extended data")?;
        assert_eq!(
            extended.parcel_name,
            sl_fake_grid::scenario::STOCK_PARCEL_NAME
        );
        // A byte count carried as a float: compared by its bits, since the
        // fixture's value travels the wire unchanged rather than being
        // computed.
        assert_eq!(
            extended.script_size_bytes.to_bits(),
            sl_fake_grid::scenario::STOCK_SCRIPT_MEMORY_BYTES.to_bits()
        );
        assert_eq!(extended.public_urls, 1);

        // The filter is the region's work: a name that matches nothing empties
        // the report, and the object's own name fills it again.
        for (filter, expected) in [("nothing here", 0), (&row.task_name, 1)] {
            running
                .commands
                .send(Command::RequestLandStat {
                    report_type: sl_client_tokio::LandStatReportType::TopScripts,
                    // STAT_FILTER_BY_OBJECT
                    request_flags: 0x0000_0004,
                    filter: filter.to_owned(),
                    parcel_local_id: whole_region,
                })
                .await?;
            let narrowed = running
                .wait_for(|event| match event {
                    Event::LandStatReply { items, .. } => Some(items.len()),
                    _ => None,
                })
                .await?;
            assert_eq!(narrowed, expected, "filtering by object name `{filter}`");
        }

        // A collider report is a different list, and the stock scene has
        // nothing in it — an empty report, not a missing one.
        running
            .commands
            .send(Command::RequestLandStat {
                report_type: sl_client_tokio::LandStatReportType::TopColliders,
                request_flags: 0,
                filter: String::new(),
                parcel_local_id: whole_region,
            })
            .await?;
        let colliders = running
            .wait_for(|event| match event {
                Event::LandStatReply {
                    report_type: sl_client_tokio::LandStatReportType::TopColliders,
                    items,
                    ..
                } => Some(items.len()),
                _ => None,
            })
            .await?;
        assert_eq!(colliders, 0);

        // The return the window sends: the whole region, `RT_NONE`, the task
        // ids the report named. The object dies.
        running
            .commands
            .send(Command::ReturnParcelObjects {
                local_id: sl_client_tokio::ScopedParcelId::new(
                    circuit,
                    sl_client_tokio::RegionLocalParcelId(-1),
                ),
                return_type: sl_client_tokio::ParcelReturnType::NONE,
                owner_ids: Vec::new(),
                task_ids: vec![row.task_id],
            })
            .await?;
        running
            .wait_for(|event| match event {
                Event::ObjectRemoved { local_id, .. }
                    if local_id.id == sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID =>
                {
                    Some(())
                }
                _ => None,
            })
            .await?;

        // And with the object gone, so is the report.
        running
            .commands
            .send(Command::RequestLandStat {
                report_type: sl_client_tokio::LandStatReportType::TopScripts,
                request_flags: 0,
                filter: String::new(),
                parcel_local_id: whole_region,
            })
            .await?;
        let after = running
            .wait_for(|event| match event {
                Event::LandStatReply {
                    report_type: sl_client_tokio::LandStatReportType::TopScripts,
                    items,
                    ..
                } => Some(items.len()),
                _ => None,
            })
            .await?;
        assert_eq!(after, 0);
        Ok(())
    }

    /// The region's ground arrives as every one of its land patches, each
    /// stamped with the region handle, carrying the heights the fixture
    /// declares — plus the wind layer's two patches.
    #[tokio::test]
    async fn arrival_streams_the_regions_ground() -> Result<(), TestError> {
        let terrain = sl_fake_grid::TerrainFixture {
            wind: Some([1.5, -2.5]),
            ..sl_fake_grid::TerrainFixture::default()
        }
        .with_heights(sl_fake_grid::Heightfield::Slope {
            low: 21.0,
            high: 41.0,
        });
        let region = RegionConfig {
            terrain: terrain.clone(),
            ..RegionConfig::default()
        };
        let expected_handle = sl_proto::RegionHandle::from_grid(region.grid_x, region.grid_y);
        let mut running = start_in(vec![region]).await?;

        let mut land: Vec<sl_proto::TerrainPatch> = Vec::new();
        let mut wind: Vec<sl_proto::TerrainPatch> = Vec::new();
        while land.len() < 256 || wind.len() < 2 {
            running
                .wait_for(|event| {
                    if let Event::TerrainPatch(patch) = event {
                        match patch.layer {
                            sl_proto::TerrainLayerType::Land => land.push((**patch).clone()),
                            sl_proto::TerrainLayerType::Wind => wind.push((**patch).clone()),
                            _other => {}
                        }
                    }
                    Some(())
                })
                .await?;
        }

        assert_eq!(land.len(), 256, "one patch per 16 m cell of the region");
        // Every patch position exactly once, all under the region's handle.
        let mut positions: Vec<(u32, u32)> = land.iter().map(|p| (p.patch_x, p.patch_y)).collect();
        positions.sort_unstable();
        positions.dedup();
        assert_eq!(positions.len(), 256);
        assert!(
            land.iter()
                .all(|patch| patch.region_handle == expected_handle && patch.size == 16),
            "every patch carries the region handle at the standard patch size"
        );
        // The ground comes outwards from the agent, who lands at the region's
        // centre — the corner four patches share — and its far corners last.
        let mut opening: Vec<(u32, u32)> = land
            .iter()
            .take(4)
            .map(|patch| (patch.patch_x, patch.patch_y))
            .collect();
        opening.sort_unstable();
        assert!(
            opening.contains(&(8, 8))
                && opening
                    .iter()
                    .all(|&(x, y)| (7..=9).contains(&x) && (7..=9).contains(&y)),
            "the ground opened with {opening:?}, not with the patches round the agent"
        );
        let last = land.last().map(|patch| (patch.patch_x, patch.patch_y));
        assert!(
            matches!(last, Some((0 | 15, 0 | 15))),
            "the ground ended with {last:?}, not with a corner of the region"
        );

        // The decoded heights are the fixture's, to within the encoder's
        // quantization of the patch's range.
        for patch in &land {
            let x = f32::from(u16::try_from(patch.patch_x * 16 + 5)?);
            let y = f32::from(u16::try_from(patch.patch_y * 16 + 9)?);
            let height = patch.value(5, 9).ok_or("a patch with no cell (5, 9)")?;
            let expected = terrain.height_at(x, y);
            assert!(
                (height - expected).abs() < 0.2,
                "patch ({}, {}) cell (5, 9) decoded to {height}, not {expected}",
                patch.patch_x,
                patch.patch_y
            );
        }

        // Wind: two whole-region patches, the east then the north component.
        assert_eq!(wind.len(), 2);
        let components: Vec<f32> = wind.iter().filter_map(|patch| patch.value(0, 0)).collect();
        let expected = [1.5_f32, -2.5];
        for (got, want) in components.iter().zip(expected) {
            assert!((got - want).abs() < 0.05, "wind {got}, wanted {want}");
        }
        assert_eq!(components.len(), 2);
        Ok(())
    }

    /// A region's own environment settings are what the `ExtEnvironment`
    /// capability answers with, stamped with the region's id.
    #[tokio::test]
    async fn a_regions_environment_reaches_the_client() -> Result<(), TestError> {
        let environment = sl_proto::EnvironmentSettings {
            parcel_id: -1,
            region_id: uuid::Uuid::nil(),
            day_length: 3600,
            day_offset: 1800,
            flags: 0,
            env_version: 7,
            track_altitudes: [500.0, 1500.0, 2500.0],
            day_cycle: sl_proto::DayCycle {
                name: "Short Day".to_owned(),
                water_track: Vec::new(),
                sky_tracks: Vec::new(),
                sky_frames: std::collections::BTreeMap::new(),
                water_frames: std::collections::BTreeMap::new(),
            },
            day_asset: None,
            day_names: sl_proto::DayNames::Unnamed,
        };
        let mut running = start_in(vec![RegionConfig {
            environment: Some(environment.clone()),
            ..RegionConfig::default()
        }])
        .await?;
        let region_id = running.agent.with_sim(|sim| sim.region_id()).await;

        running
            .commands
            .send(Command::RequestEnvironment { parcel_id: None })
            .await?;
        let served = running
            .wait_for(|event| match event {
                Event::Environment(settings) => Some((**settings).clone()),
                _ => None,
            })
            .await?;
        assert_eq!(
            served,
            sl_proto::EnvironmentSettings {
                region_id,
                ..environment
            }
        );
        Ok(())
    }

    /// **An experience is admitted per land, and the region will say so.**
    ///
    /// The `ExperienceQuery` capability is what a viewer holding an injected
    /// environment asks on every parcel change: of the experiences currently
    /// pushing a sky at it, which does this parcel still allow? The ones it
    /// answers `false` for lose their injection, so an experience's sky cannot
    /// follow an agent off the land that admitted it.
    ///
    /// The fixture knob is `SimExperiences::set_parcel_experiences`, driven the
    /// way every other grid-side change is — through `with_sim`. Declaring a
    /// parcel is what makes it restrictive: an undeclared parcel admits
    /// everything, which is what a grid with one region-wide experience looks
    /// like.
    #[tokio::test]
    async fn a_parcel_answers_which_experiences_it_admits() -> Result<(), TestError> {
        let welcome = ExperienceKey::from(uuid::Uuid::from_u128(0xE1));
        let weather = ExperienceKey::from(uuid::Uuid::from_u128(0xE2));
        let mut running = start().await?;
        running
            .agent
            .with_sim(|sim| {
                sim.experiences_mut()
                    .set_parcel_experiences(7, vec![welcome]);
            })
            .await;

        for (parcel_id, expected) in [
            (7, vec![(welcome, true), (weather, false)]),
            // Parcel 8 was never declared, so it is not land-scoped at all.
            (8, vec![(welcome, true), (weather, true)]),
        ] {
            running
                .commands
                .send(Command::QueryParcelExperiences {
                    parcel_id,
                    experiences: vec![welcome, weather],
                })
                .await?;
            let answered = running
                .wait_for(|event| match event {
                    Event::ParcelExperiences {
                        parcel_id,
                        experiences,
                    } => Some((*parcel_id, experiences.clone())),
                    _ => None,
                })
                .await?;
            assert_eq!(answered, (parcel_id, expected));
        }
        Ok(())
    }

    /// **The agent arrives with five experience relationships, not five empty
    /// lists — and a preference it changes stays changed.**
    ///
    /// Five of the Experiences floater's tabs read five different capabilities,
    /// and a grid that answers every one of them with an empty array cannot
    /// show whether the viewer wired each tab to its own. The fake grid seeds
    /// them from the scenario's `setup_for_agent` hook, which is the first
    /// place that knows who logged in — so the records the Owned tab lists can
    /// name the agent as their owner, which is checked here through
    /// `GetExperienceInfo` rather than taken on trust from the list.
    ///
    /// The last half is the round trip a floater's Allow / Block button makes:
    /// `ExperiencePreferences` moves one id between the two lists, and the
    /// grid's own reply is what says so.
    #[tokio::test]
    async fn the_agent_has_five_experience_lists_and_can_move_a_preference() -> Result<(), TestError>
    {
        let mut running = start().await?;
        let agent_id = running.agent.agent_id();

        running
            .commands
            .send(Command::RequestExperiencePermissions)
            .await?;
        let (allowed, blocked) = running
            .wait_for(|event| match event {
                Event::ExperiencePermissions { allowed, blocked } => {
                    Some((allowed.clone(), blocked.clone()))
                }
                _ => None,
            })
            .await?;
        assert!(!allowed.is_empty(), "the agent admitted no experience");
        assert!(!blocked.is_empty(), "the agent blocked no experience");

        let mut lists = Vec::new();
        for (command, name) in [
            (Command::RequestOwnedExperiences, "owned"),
            (Command::RequestAdminExperiences, "admin"),
            (Command::RequestCreatorExperiences, "contributor"),
        ] {
            running.commands.send(command).await?;
            let ids = running
                .wait_for(|event| match event {
                    Event::OwnedExperiences(ids)
                    | Event::AdminExperiences(ids)
                    | Event::CreatorExperiences(ids) => Some(ids.clone()),
                    _ => None,
                })
                .await?;
            assert!(!ids.is_empty(), "the {name} list came back empty");
            lists.push((name, ids));
        }
        for (index, (name, ids)) in lists.iter().enumerate() {
            for (other_name, other) in lists.iter().skip(index.saturating_add(1)) {
                assert_ne!(ids, other, "the {name} and {other_name} lists are equal");
            }
        }

        // The Owned tab lists records that really are the agent's: the owner
        // field is the one thing a fixture seeded before the login could not
        // have got right.
        let owned = lists
            .first()
            .map(|(_name, ids)| ids.clone())
            .ok_or("no owned list")?;
        running
            .commands
            .send(Command::RequestExperienceInfo {
                experience_ids: owned.clone(),
            })
            .await?;
        let infos = running
            .wait_for(|event| match event {
                Event::ExperienceInfo(infos) => Some(infos.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(infos.len(), owned.len());
        for info in &infos {
            assert!(!info.missing, "{} resolved to nothing", info.public_id);
            assert_eq!(
                info.owner,
                Some(agent_id),
                "{} is in the agent's owned list and owned by somebody else",
                info.name
            );
        }

        // Block one of the admitted experiences: the reply carries both lists,
        // with the id moved across.
        let target = allowed.first().copied().ok_or("no admitted experience")?;
        running
            .commands
            .send(Command::SetExperiencePermission {
                experience_id: target,
                permission: ExperiencePermission::Block,
            })
            .await?;
        let (allowed_after, blocked_after) = running
            .wait_for(|event| match event {
                Event::ExperiencePermissions { allowed, blocked } => {
                    Some((allowed.clone(), blocked.clone()))
                }
                _ => None,
            })
            .await?;
        assert!(
            !allowed_after.contains(&target),
            "the blocked experience is still admitted"
        );
        assert!(
            blocked_after.contains(&target),
            "the blocked experience did not reach the blocked list"
        );
        Ok(())
    }

    #[tokio::test]
    async fn named_xfer_file_downloads_and_re_arms() -> Result<(), TestError> {
        let mut running = start().await?;
        for _round in 0..2 {
            running
                .commands
                .send(Command::RequestXfer {
                    filename: sl_fake_grid::scenario::STOCK_XFER_FILE.to_owned(),
                })
                .await?;
            let data = running
                .wait_for(|event| match event {
                    Event::XferDownloaded { data, .. } => Some(data.clone()),
                    _ => None,
                })
                .await?;
            assert_eq!(data, sl_fake_grid::scenario::STOCK_XFER_FILE_BODY);
        }
        // An unknown name is refused with an abort, not a hang.
        running
            .commands
            .send(Command::RequestXfer {
                filename: "missing.txt".to_owned(),
            })
            .await?;
        let result = running
            .wait_for(|event| match event {
                Event::XferAborted { result, .. } => Some(*result),
                _ => None,
            })
            .await?;
        assert_eq!(result, -1);
        Ok(())
    }

    #[tokio::test]
    async fn task_inventory_and_item_asset_round_trip() -> Result<(), TestError> {
        let mut running = start().await?;
        let task = sl_fake_grid::scenario::stock_scripted_object();
        let script = sl_fake_grid::scenario::stock_script_item();

        running
            .commands
            .send(Command::FetchTaskInventory {
                target: sl_client_tokio::ScopedObjectId::new(
                    running.circuit,
                    sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                ),
                held_serial: None,
            })
            .await?;
        let (serial, items) = running
            .wait_for(|event| match event {
                Event::TaskInventoryContents {
                    task: got,
                    serial,
                    items,
                } if *got == task => Some((*serial, items.clone())),
                _ => None,
            })
            .await?;
        assert_eq!(serial, 1);
        // The grid imitates Second Life, which lists no script's asset id,
        // even to its owner (`book/src/gridspec/lsl.md` § `new_asset` and the
        // item); the source is read by the item.
        let withheld = |item: sl_proto::TaskInventoryItem| sl_proto::TaskInventoryItem {
            asset_id: None,
            ..item
        };
        assert_eq!(
            items,
            vec![
                withheld(script.clone()),
                withheld(sl_fake_grid::scenario::stock_broken_script_item())
            ]
        );

        let asset_id = sl_proto::AssetKey::from(uuid::Uuid::nil());
        running
            .commands
            .send(Command::FetchTaskItemAsset {
                task,
                item_id: script.item_id,
                asset_id,
                asset_type: script.asset_type,
            })
            .await?;
        let data = running
            .wait_for(|event| match event {
                Event::TaskItemAssetReceived {
                    task: got_task,
                    item,
                    data,
                    ..
                } if *got_task == task && *item == script.item_id => Some(data.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(data, sl_fake_grid::scenario::STOCK_SCRIPT_BODY);

        // An item the fixtures do not hold is refused as an unknown source.
        running
            .commands
            .send(Command::FetchTaskItemAsset {
                task,
                item_id: sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0xBAD)),
                asset_id,
                asset_type: script.asset_type,
            })
            .await?;
        let status = running
            .wait_for(|event| match event {
                Event::TransferFailed { status, .. } => Some(*status),
                _ => None,
            })
            .await?;
        assert_eq!(status, sl_proto::TransferStatus::UnknownSource);
        Ok(())
    }

    /// Uploads `source` over `UpdateScriptTask` to the stock scripted object's
    /// `item`, running, and returns the answer: `compiled`, the errors, and the
    /// asset it names.
    async fn upload_task_script(
        running: &mut Running,
        item: sl_types::key::InventoryKey,
        source: &[u8],
    ) -> Result<
        (
            bool,
            Vec<sl_client_tokio::ScriptCompileError>,
            Option<uuid::Uuid>,
        ),
        TestError,
    > {
        send_task_script(running, item, source).await?;
        running
            .wait_for(|event| match event {
                Event::ScriptUploaded {
                    compiled,
                    errors,
                    new_asset,
                    ..
                } => Some((*compiled, errors.clone(), *new_asset)),
                _ => None,
            })
            .await
    }

    /// Asks the client to save `source` over `UpdateScriptTask` into the
    /// stock scripted object's `item`, running.
    async fn send_task_script(
        running: &Running,
        item: sl_types::key::InventoryKey,
        source: &[u8],
    ) -> Result<(), TestError> {
        running
            .commands
            .send(Command::UploadScript {
                location: sl_client_tokio::ScriptUploadLocation::TaskInventory {
                    task_id: sl_fake_grid::scenario::stock_scripted_object(),
                    item_id: item,
                    running: true,
                    experience: None,
                },
                target: sl_client_tokio::ScriptTarget::Mono,
                source: source.to_vec(),
            })
            .await?;
        Ok(())
    }

    /// Saves `source` into the stock scripted object's `item` while the
    /// object is still its fixture creator's, and is refused before it is
    /// handed an uploader, as OpenSim refuses an agent that may not modify
    /// the object.
    async fn refused_as_a_stranger(
        running: &mut Running,
        item: sl_types::key::InventoryKey,
        source: &[u8],
    ) -> Result<(), TestError> {
        send_task_script(running, item, source).await?;
        let reason = running
            .wait_for(|event| match event {
                Event::AssetUploadFailed { reason } => Some(reason.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(reason, "No permissions to edit objec");
        Ok(())
    }

    /// Makes the logged-in agent the owner of the stock scripted object and
    /// what it holds: only who may modify a prim may save a script in it.
    async fn give_the_scripted_object(running: &Running) -> Result<(), TestError> {
        let agent = running
            .agent
            .with_sim(|sim| sim.agent_id())
            .await
            .ok_or("the session has no agent")?;
        let given = running
            .agent
            .with_world(|world, _sim| {
                world.give_object(
                    sl_fake_grid::scenario::stock_scripted_object(),
                    sl_proto::OwnerKey::Agent(agent),
                )
            })
            .await;
        given.ok_or("the region has no stock scripted object")?;
        Ok(())
    }

    /// Asks whether the stock scripted object's `item` runs, and returns the
    /// answer — `None` when the grid answers nothing before a listing asked
    /// for after it arrives.
    async fn script_running(
        running: &mut Running,
        item: sl_types::key::InventoryKey,
    ) -> Result<Option<bool>, TestError> {
        let task = sl_fake_grid::scenario::stock_scripted_object();
        running
            .commands
            .send(Command::RequestScriptRunning {
                object_id: task,
                item_id: item,
            })
            .await?;
        // The listing is asked for after the question and answered on the same
        // circuit, so an answer the grid was going to give is in front of it.
        running
            .commands
            .send(Command::FetchTaskInventory {
                target: sl_client_tokio::ScopedObjectId::new(
                    running.circuit,
                    sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                ),
                held_serial: None,
            })
            .await?;
        let mut answer = None;
        running
            .wait_until("the run state, then the listing", |event| match event {
                Event::ScriptRunning {
                    item_id,
                    running: runs,
                    ..
                } if *item_id == item => {
                    answer = Some(*runs);
                    false
                }
                Event::TaskInventoryContents { task: got, .. } => *got == task,
                _other => false,
            })
            .await?;
        Ok(answer)
    }

    /// A script upload is compiled as the imitated grid compiles it: the
    /// stock broken script's source is refused with the grid's error at the
    /// grid's place, stored all the same, and leaves the script stopped
    /// (Second Life) or without an instance (OpenSim); a clean source then
    /// compiles and runs. `book/src/gridspec/lsl.md` § Compiling.
    #[tokio::test]
    async fn a_script_upload_is_compiled_as_the_imitated_grid_compiles_it() -> Result<(), TestError>
    {
        let item = sl_fake_grid::scenario::stock_broken_script_item().item_id;
        let broken = sl_fake_grid::scenario::STOCK_BROKEN_SCRIPT_BODY;
        let clean = sl_fake_grid::scenario::STOCK_SCRIPT_BODY;
        for (grid, first_error, raw_start, after_failure) in [
            (
                ImitatedGrid::SecondLife,
                (5, 21),
                "(4, 20) : ERROR : ",
                Some(false),
            ),
            (ImitatedGrid::OpenSim, (5, 21), "(4,20) Error: ", None),
        ] {
            let mut running = start_configured(vec![RegionConfig::default()], None, grid).await?;
            refused_as_a_stranger(&mut running, item, clean).await?;
            give_the_scripted_object(&running).await?;
            let (compiled, errors, new_asset) =
                upload_task_script(&mut running, item, broken).await?;
            assert!(!compiled, "{grid:?}: a missing expression compiled");
            let error = errors.first().ok_or("a failed compile named no error")?;
            assert_eq!(
                (error.line, error.column),
                (Some(first_error.0), Some(first_error.1)),
                "{grid:?}: {error:?}"
            );
            assert!(
                error.raw.starts_with(raw_start),
                "{grid:?}: {:?}",
                error.raw
            );
            if grid == ImitatedGrid::OpenSim {
                assert_eq!(
                    new_asset,
                    Some(item.uuid()),
                    "OpenSim names the item's own id"
                );
            } else {
                assert_ne!(new_asset, Some(item.uuid()));
            }
            assert_eq!(
                script_running(&mut running, item).await?,
                after_failure,
                "{grid:?}: the run state after a failed compile"
            );

            let (compiled, errors, _new_asset) =
                upload_task_script(&mut running, item, clean).await?;
            assert!(compiled, "{grid:?}: {errors:?}");
            assert!(errors.is_empty(), "{grid:?}: {errors:?}");
            assert_eq!(
                script_running(&mut running, item).await?,
                Some(true),
                "{grid:?}: a clean upload asked to run runs"
            );
        }
        Ok(())
    }

    /// An item a capability upload **rewrote** is pushed to the client on a
    /// Second-Life-flavoured grid and on no other — the divergent half of
    /// `sl_fake_grid::UploadAnnouncements`, asserted from the client's side
    /// because that is the side it is visible from. The other half, an item an
    /// upload *created*, is
    /// [`no_flavour_announces_an_item_a_capability_upload_created`].
    ///
    /// Worth both flavours rather than one: a viewer that waits for a push
    /// after a save works against the flavour that sends one and hangs against
    /// the flavour that does not, and a viewer that ignores the push and reads
    /// the capability's own response works against both — but then keeps an
    /// item naming the asset the save replaced, which is the trade this row
    /// makes visible. Only running the two shows which kind this workspace's
    /// client is.
    #[tokio::test]
    async fn only_a_second_life_flavoured_grid_announces_an_item_an_upload_rewrote()
    -> Result<(), TestError> {
        let item = sl_fake_grid::scenario::fixture_item_id(sl_proto::AssetType::Notecard);

        // Second Life: the legacy UDP push follows the completion. In one wait,
        // because the two travel by different roads (an HTTP response and a UDP
        // packet) and neither order is promised.
        let mut running = start_configured(
            vec![RegionConfig::default()],
            None,
            ImitatedGrid::SecondLife,
        )
        .await?;
        save_over_seeded_notecard(&running, item).await?;
        let mut completed = false;
        let mut announced = false;
        running
            .wait_until(
                "the save's completion and its legacy announcement",
                |event| {
                    match event {
                        Event::AssetUploaded { .. } => completed = true,
                        Event::InventoryItemCreated { item: got, .. } if got.item_id == item => {
                            announced = true;
                        }
                        _other => {}
                    }
                    completed && announced
                },
            )
            .await?;

        // OpenSim: the completion, and nothing else. The task-inventory listing
        // is the terminating condition — it is requested *after* the save
        // finished and answered on the same circuit, so an announcement the
        // save was going to make would already have arrived.
        let mut running =
            start_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        save_over_seeded_notecard(&running, item).await?;
        running
            .wait_until("the save's completion", |event| {
                matches!(event, Event::AssetUploaded { .. })
            })
            .await?;
        running
            .commands
            .send(Command::FetchTaskInventory {
                target: sl_client_tokio::ScopedObjectId::new(
                    running.circuit,
                    sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                ),
                held_serial: None,
            })
            .await?;
        let mut spoke = false;
        running
            .wait_until("the listing that follows the save", |event| match event {
                Event::InventoryItemCreated { item: got, .. } if got.item_id == item => {
                    spoke = true;
                    true
                }
                Event::TaskInventoryContents { .. } => true,
                _other => false,
            })
            .await?;
        assert!(
            !spoke,
            "an OpenSim-flavoured grid announced an item a capability upload rewrote"
        );
        Ok(())
    }

    /// The trade the test above makes visible, taken: **the held item follows
    /// the save even on the grid that says nothing about it.**
    ///
    /// On the flavour that announces, the push rebinds the item and every later
    /// read is right by accident of the grid's manners. On the flavour that does
    /// not, the completion is the only word there is — so a client that files
    /// nothing from it keeps an item naming the asset the save **replaced** for
    /// the rest of the login. That is not an abstraction: the folder page a
    /// viewer resolves a row from is the held item, so re-opening a just-saved
    /// notecard fetches the body from before the save (and on OpenSim a fresh
    /// notecard's placeholder asset is a single NUL byte, which reads as an
    /// empty notecard — a save that appears to have been thrown away).
    ///
    /// Asserted through the folder **page**, not through the asset store,
    /// because the page is what the viewer reads: the question is not "did the
    /// grid keep the bytes" (it did, either way) but "does this client still
    /// know where they are".
    ///
    /// Both flavours, because they withhold different halves and the client must
    /// not need either: OpenSim echoes the rewritten item in the completion and
    /// announces nothing, Second Life announces the rewrite and omits the item
    /// from the completion — so the OpenSim leg is the one that fails without
    /// the rebind, and the Second Life leg is the one that fails without taking
    /// the item from the id the client sent.
    #[tokio::test]
    async fn a_save_rebinds_the_held_item_on_a_grid_that_announces_nothing() -> Result<(), TestError>
    {
        for imitates in [ImitatedGrid::OpenSim, ImitatedGrid::SecondLife] {
            a_save_rebinds_the_held_item(imitates).await?;
        }
        Ok(())
    }

    /// One flavour's leg of
    /// [`a_save_rebinds_the_held_item_on_a_grid_that_announces_nothing`].
    async fn a_save_rebinds_the_held_item(imitates: ImitatedGrid) -> Result<(), TestError> {
        let item = sl_fake_grid::scenario::fixture_item_id(sl_proto::AssetType::Notecard);
        let mut running = start_configured(vec![RegionConfig::default()], None, imitates).await?;

        // Find the item's folder, and fetch it, so the page asserted below is
        // answered out of the held model rather than out of an empty one.
        running.commands.send(Command::QueryInventoryRoots).await?;
        let root = running
            .wait_for(|event| match event {
                Event::InventoryRoots { agent_root, .. } => *agent_root,
                _other => None,
            })
            .await?;
        let folder = fetch_folder_holding(&mut running, root, item).await?;

        // The asset the item names *before* the save — the thing that must not
        // survive it.
        let before = held_item_asset(&mut running, folder, item).await?;
        save_over_seeded_notecard(&running, item).await?;
        let saved = running
            .wait_for(|event| match event {
                Event::AssetUploaded { new_asset, .. } => Some(*new_asset),
                _other => None,
            })
            .await?;
        assert_ne!(
            saved, before,
            "{imitates:?}: the save stored the asset the item already had, so this proves nothing"
        );

        let after = held_item_asset(&mut running, folder, item).await?;
        assert_eq!(
            after, saved,
            "{imitates:?}: the held item still names the asset the save replaced, so every later \
             read of it — a re-opened notecard included — fetches the body from before the save"
        );
        Ok(())
    }

    /// Fetch the folders under `root` and return the one `item` is filed in,
    /// with its contents loaded — the descendents reply is waited for, so a
    /// later folder query is answered from a model that has them.
    async fn fetch_folder_holding(
        running: &mut Running,
        root: sl_types::key::InventoryFolderKey,
        item: sl_types::key::InventoryKey,
    ) -> Result<sl_types::key::InventoryFolderKey, TestError> {
        // The root's own descendents name every system folder under it.
        running
            .commands
            .send(Command::QueryInventoryFolder {
                folder: root,
                before: None,
                limit: 200,
            })
            .await?;
        let children = running
            .wait_for(|event| match event {
                Event::InventoryDescendents {
                    folder_id, folders, ..
                } if *folder_id == root => Some(folders.clone()),
                _other => None,
            })
            .await?;
        // Fetch each of them and take the one the item turns up in. The fixture
        // files an item by its class, so this is the Notecards folder — asked
        // for by where the item *is* rather than by a folder id derived twice.
        for child in children {
            running
                .commands
                .send(Command::QueryInventoryFolder {
                    folder: child.folder_id,
                    before: None,
                    limit: 200,
                })
                .await?;
            let holds = running
                .wait_for(|event| match event {
                    Event::InventoryDescendents {
                        folder_id, items, ..
                    } if *folder_id == child.folder_id => {
                        Some(items.iter().any(|held| held.item_id == item))
                    }
                    _other => None,
                })
                .await?;
            if holds {
                return Ok(child.folder_id);
            }
        }
        Err("no folder under the agent root holds the seeded notecard".into())
    }

    /// The asset id `item` carries in the **held** model, read the way a viewer
    /// reads it: a folder page, answered then and there out of the model.
    async fn held_item_asset(
        running: &mut Running,
        folder: sl_types::key::InventoryFolderKey,
        item: sl_types::key::InventoryKey,
    ) -> Result<sl_proto::Uuid, TestError> {
        running
            .commands
            .send(Command::QueryInventoryFolder {
                folder,
                before: None,
                limit: 200,
            })
            .await?;
        let items = running
            .wait_for(|event| match event {
                Event::InventoryFolderPage {
                    folder: got, items, ..
                } if *got == folder => Some(std::sync::Arc::clone(items)),
                _other => None,
            })
            .await?;
        items
            .iter()
            .find(|held| held.item_id == item)
            .map(|held| held.asset_id)
            .ok_or_else(|| "the seeded notecard is not in its own folder's page".into())
    }

    /// A `NewFileAgentInventory` upload's **new** item is announced by neither
    /// flavour — the half of `sl_fake_grid::UploadAnnouncements` the two live
    /// grids agree on.
    ///
    /// Both halves again, and for a sharper reason than the save's test has:
    /// this is the half that was filled in by reasoning from the other and
    /// filled in *wrong*, so the Second Life leg is not "the same as OpenSim,
    /// obviously" — it is the leg that used to push and was measured (aditi,
    /// 2026-09-08) not to. A client that reads the completion's response body,
    /// as the reference viewer and this workspace's do, sees the created item
    /// either way; one that waits for a push waits forever on every grid there
    /// is.
    #[tokio::test]
    async fn no_flavour_announces_an_item_a_capability_upload_created() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut running =
                start_configured(vec![RegionConfig::default()], None, imitates).await?;
            running.commands.send(Command::QueryInventoryRoots).await?;
            let root = running
                .wait_for(|event| match event {
                    Event::InventoryRoots { agent_root, .. } => *agent_root,
                    _ => None,
                })
                .await?;
            // What each grid's uploader takes: Second Life no notecard at
            // all, and a texture only at its price; OpenSim anything, free.
            let (asset_type, inventory_type, expected_upload_cost, data) = match imitates {
                ImitatedGrid::SecondLife => (
                    sl_proto::AssetType::Texture,
                    sl_proto::InventoryType::Texture,
                    10,
                    sl_test_assets::RgbaImage::solid(64, sl_test_assets::markers::RED).j2c()?,
                ),
                ImitatedGrid::OpenSim => (
                    sl_proto::AssetType::Notecard,
                    sl_proto::InventoryType::Notecard,
                    0,
                    b"Linden text version 2\n{\nLLEmbeddedItems version 1\n{\ncount 0\n}\nText length 0\n}\n".to_vec(),
                ),
            };
            running
                .commands
                .send(Command::UploadAsset {
                    folder_id: root,
                    asset_type,
                    inventory_type,
                    name: "created-by-upload".to_owned(),
                    description: "the item whose announcement is under test".to_owned(),
                    next_owner_mask: Permissions::DEFAULT_NEXT_OWNER,
                    group_mask: Permissions::NONE,
                    everyone_mask: Permissions::NONE,
                    expected_upload_cost,
                    data,
                })
                .await?;
            let mut created = None;
            running
                .wait_until("the upload's completion", |event| match event {
                    Event::AssetUploaded {
                        new_inventory_item, ..
                    } => {
                        created = *new_inventory_item;
                        true
                    }
                    _other => false,
                })
                .await?;
            let created = created.ok_or("the upload minted no inventory item")?;

            // The same terminating condition the save's OpenSim leg uses: a
            // listing requested *after* the completion and answered on the same
            // circuit, so an announcement the upload was going to make would
            // already have overtaken it.
            running
                .commands
                .send(Command::FetchTaskInventory {
                    target: sl_client_tokio::ScopedObjectId::new(
                        running.circuit,
                        sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                    ),
                    held_serial: None,
                })
                .await?;
            let mut spoke = false;
            running
                .wait_until("the listing that follows the upload", |event| match event {
                    Event::InventoryItemCreated { item: got, .. }
                        if got.item_id == sl_types::key::InventoryKey::from(created) =>
                    {
                        spoke = true;
                        true
                    }
                    Event::TaskInventoryContents { .. } => true,
                    _other => false,
                })
                .await?;
            assert!(
                !spoke,
                "a {imitates:?}-flavoured grid announced an item a capability upload created"
            );

            // And the other half of the same fact: because nothing announces
            // it, the item is in inventory only if the client filed it from the
            // completion itself. A folder query is answered from the *held*
            // model then and there — a fetch it may also schedule cannot have
            // replied before the page it returns — so finding the item in this
            // first page is finding it in the model, with no re-fetch involved.
            running
                .commands
                .send(Command::QueryInventoryFolder {
                    folder: root,
                    before: None,
                    limit: 200,
                })
                .await?;
            let items = running
                .wait_for(|event| match event {
                    Event::InventoryFolderPage { folder, items, .. } if *folder == root => {
                        Some(std::sync::Arc::clone(items))
                    }
                    _other => None,
                })
                .await?;
            let filed = items
                .iter()
                .find(|item| item.item_id == sl_types::key::InventoryKey::from(created))
                .ok_or("the item the upload created is not in its own folder")?;
            assert_eq!(filed.name, "created-by-upload");
            assert_eq!(
                filed.description,
                "the item whose announcement is under test"
            );
            // The classes the request named: the client files the item from
            // its own request and the completion.
            assert_eq!(filed.asset_type, asset_type);
            assert_eq!(filed.inv_type, inventory_type);
            // The grid reported what it granted, so those masks are the item's
            // — not the ones the request asked for, and not a guess.
            assert_eq!(
                filed.permissions.next_owner,
                sl_proto::Permissions::from_bits(0x0008_e000)
            );
        }
        Ok(())
    }

    /// Saves a fresh body over the seeded notecard fixture through the
    /// `UpdateNotecardAgentInventory` capability — the in-place save both live
    /// grids serve, and the one whose announcement they disagree about.
    async fn save_over_seeded_notecard(
        running: &Running,
        item: sl_types::key::InventoryKey,
    ) -> Result<(), TestError> {
        // The fixture's own edited body, so the bytes are a notecard the
        // workspace's decoder accepts rather than a string this test invented.
        let body = sl_test_assets::inventory::seeded_assets()?
            .into_iter()
            .find(|asset| asset.asset_type == sl_proto::AssetType::Notecard)
            .ok_or("no seeded notecard fixture")?
            .edited_body;
        running
            .commands
            .send(Command::UpdateInventoryAsset {
                location: sl_client_tokio::AssetUpdateLocation::AgentInventory { item_id: item },
                asset_type: sl_client_tokio::UpdatableAssetType::Notecard,
                data: body,
            })
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn estate_covenant_round_trips() -> Result<(), TestError> {
        let mut running = start().await?;
        running
            .commands
            .send(Command::FetchEstateCovenantAsset)
            .await?;
        let data = running
            .wait_for(|event| match event {
                Event::EstateCovenantAssetReceived { data, .. } => Some(data.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(data, sl_fake_grid::scenario::STOCK_COVENANT_BODY);
        Ok(())
    }

    /// The RAW heightmap transfers are an estate manager's: a resident's
    /// download is ignored without a word, as both grids ignore it
    /// (`terrain-editing`, 2026-10-18); a manager's upload becomes the
    /// region's ground, sent to every viewer and read back by the next
    /// download.
    #[tokio::test]
    async fn terrain_raw_download_and_upload_round_trip() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut running = join(&grid, "First").await?;
        let mut resident = join(&grid, "Second").await?;
        let mut server_events = running.agent.events();

        resident
            .commands
            .send(Command::RequestRegionTerrainDownload {
                viewer_filename: "refused.raw".to_owned(),
            })
            .await?;
        let refused = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match resident.events.recv().await {
                    Some(Event::ServerFileDownloaded { .. }) | None => return,
                    Some(_) => {}
                }
            }
        })
        .await;
        assert!(
            refused.is_err(),
            "a resident was sent the region's RAW file"
        );

        running
            .commands
            .send(Command::RequestRegionTerrainDownload {
                viewer_filename: "terrain.raw".to_owned(),
            })
            .await?;
        let data = wait_on(&mut running.events, |event| match event {
            Event::ServerFileDownloaded {
                viewer_filename,
                data,
            } if viewer_filename == "terrain.raw" => Some(data.clone()),
            _ => None,
        })
        .await?;
        // The stock scenario names no RAW file, so the download is the
        // region's own ground — the same heights the LAND patches carried.
        assert_eq!(data, sl_fake_grid::TerrainFixture::default().to_raw());

        // Upload a different heightmap; the grid pulls it and keeps it.
        let uploaded = sl_fake_grid::flat_terrain_raw(42);
        running
            .commands
            .send(Command::RequestRegionTerrainUpload {
                viewer_filename: "new.raw".to_owned(),
                data: uploaded.clone(),
            })
            .await?;
        let byte_count = wait_on(&mut running.events, |event| match event {
            Event::XferUploaded {
                viewer_filename,
                byte_count,
                ..
            } if viewer_filename == "new.raw" => Some(*byte_count),
            _ => None,
        })
        .await?;
        assert_eq!(byte_count, uploaded.len());
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, server_events.recv()).await??;
            if let ServerEvent::XferReceived { filename, data, .. } = &event
                && filename == "new.raw"
            {
                assert_eq!(*data, uploaded);
                break;
            }
        }

        // The upload is the region's ground now: both viewers are sent it
        // (the arrival's ground at the stock height is not it).
        for viewer in [&mut running, &mut resident] {
            let _sent = wait_on(&mut viewer.events, |event| match event {
                Event::TerrainPatch(patch) if patch.layer.is_land() => patch
                    .value(8, 8)
                    .filter(|height| (height - 42.0).abs() < 0.1),
                _ => None,
            })
            .await?;
        }

        // A following download reads the loaded ground back.
        running
            .commands
            .send(Command::RequestRegionTerrainDownload {
                viewer_filename: "again.raw".to_owned(),
            })
            .await?;
        let data = wait_on(&mut running.events, |event| match event {
            Event::ServerFileDownloaded {
                viewer_filename,
                data,
            } if viewer_filename == "again.raw" => Some(data.clone()),
            _ => None,
        })
        .await?;
        assert_eq!(data, sl_fake_grid::TerrainFixture::flat(42.0).to_raw());
        Ok(())
    }

    /// The WebRTC voice signalling path end to end through the real client:
    /// the region advertises WebRTC (`SimulatorFeatures.VoiceServerType`,
    /// the arrival `RequiredVoiceVersion` push), a spatial offer is answered
    /// (`Event::VoiceAccountProvisioned`), the ICE trickle lands grid-side,
    /// the parcel channel is the region id, and logout closes the session.
    #[tokio::test]
    async fn voice_signalling_round_trips_through_the_real_client() -> Result<(), TestError> {
        let mut running = start().await?;
        let region_id = running.agent.with_sim(|sim| sim.region_id()).await;
        let mut server_events = running.agent.events();

        // The backend advertisement reaches the client both ways.
        let mut features_seen = false;
        let mut version_seen = false;
        while !(features_seen && version_seen) {
            running
                .wait_for(|event| match event {
                    Event::SimulatorFeatures(features)
                        if features.voice_server_type.as_deref() == Some("webrtc") =>
                    {
                        Some(true)
                    }
                    Event::RequiredVoiceVersion(version)
                        if version.voice_server_type.as_deref() == Some("webrtc") =>
                    {
                        Some(false)
                    }
                    _ => None,
                })
                .await
                .map(|is_features| {
                    if is_features {
                        features_seen = true;
                    } else {
                        version_seen = true;
                    }
                })?;
        }

        // Offer in → answer out.
        let offer = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
            m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n\
            a=setup:actpass\r\na=mid:0\r\na=sendrecv\r\na=rtpmap:111 opus/48000/2\r\n";
        running
            .commands
            .send(Command::RequestVoiceAccount {
                request: VoiceProvisionRequest::webrtc(offer, "local", None),
            })
            .await?;
        let info = running
            .wait_for(|event| match event {
                Event::VoiceAccountProvisioned(info) => Some(info.clone()),
                _ => None,
            })
            .await?;
        assert!(info.is_webrtc());
        assert_eq!(info.jsep_type.as_deref(), Some("answer"));
        let viewer_session = info.viewer_session.clone().ok_or("no viewer session")?;
        let answer = info.jsep_sdp.clone().ok_or("no answer sdp")?;
        assert!(answer.lines().any(|line| line == "a=setup:passive"));
        assert!(answer.lines().any(|line| line == "a=ice-ufrag:fakegrid"));

        // The ICE trickle is recorded on the grid-side connection.
        let candidate = sl_client_tokio::IceCandidate {
            sdp_mid: "0".to_owned(),
            sdp_mline_index: 0,
            candidate: "candidate:1 1 udp 2122260223 192.168.1.10 51234 typ host".to_owned(),
        };
        running
            .commands
            .send(Command::SendVoiceSignaling {
                viewer_session: viewer_session.clone(),
                candidates: vec![candidate.clone()],
                completed: false,
            })
            .await?;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, server_events.recv()).await??;
            if let ServerEvent::VoiceSignalingReceived {
                viewer_session: seen,
                candidates,
                known,
                ..
            } = &event
            {
                assert_eq!(seen, &viewer_session);
                assert_eq!(candidates, &vec![candidate.clone()]);
                assert!(known);
                break;
            }
        }
        let recorded = running
            .agent
            .with_sim(|sim| {
                sim.voice()
                    .connection(&viewer_session)
                    .map(|connection| connection.ice_candidates.clone())
            })
            .await;
        assert_eq!(recorded, Some(vec![candidate]));

        // The parcel channel is the region id (SL's estate-wide WebRTC
        // channel form).
        running
            .commands
            .send(Command::RequestParcelVoiceInfo)
            .await?;
        let parcel = running
            .wait_for(|event| match event {
                Event::ParcelVoiceInfo(info) => Some(info.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(parcel.channel_uri, Some(VoiceChannelUri::Id(region_id)));

        // Logout tears the connection down.
        running
            .commands
            .send(Command::RequestVoiceAccount {
                request: VoiceProvisionRequest::webrtc_logout(viewer_session.clone()),
            })
            .await?;
        running
            .wait_for(|event| match event {
                Event::VoiceAccountProvisioned(info)
                    if info.viewer_session.as_deref() == Some(viewer_session.as_str())
                        && info.jsep_sdp.is_none() =>
                {
                    Some(())
                }
                _ => None,
            })
            .await?;
        let closed = running
            .agent
            .with_sim(|sim| sim.voice().connection(&viewer_session).is_none())
            .await;
        assert!(closed);
        Ok(())
    }

    /// The other flavour introduces itself the other way, through the real
    /// client: `SimulatorFeatures` carries the `OpenSimExtras` block with the
    /// grid's own URLs, and the region speaks no voice at all — no
    /// `VoiceServerType`, no `RequiredVoiceVersion` push on arrival, and a
    /// provision request refused for want of a backend. Both strings appear
    /// nowhere in OpenSim's sources, and both of its voice modules are off in
    /// a stock region.
    ///
    /// Runs the loop itself rather than going through [`start_imitating`]
    /// because the claim is about an event that must **not** arrive, and a
    /// wait that stepped over the arrival burst on its way to the handshake
    /// would have consumed the push this is looking for. Here nothing reads
    /// the stream before the loop below does.
    #[tokio::test]
    async fn an_opensim_flavoured_grid_introduces_itself_as_opensim() -> Result<(), TestError> {
        let (grid, client, _agent) =
            connect_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        let login_uri = grid.login_uri();
        let LiveSession {
            events: mut event_rx,
            commands: command_tx,
            capabilities: mut caps_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        // A viewer arriving anywhere asks for voice the only way this
        // workspace knows how to ask -- WebRTC, since Vivox is implemented
        // nowhere here. A silent region refuses it.
        let offer = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
            m=audio 9 UDP/TLS/RTP/SAVPF 111\r\nc=IN IP4 0.0.0.0\r\n\
            a=setup:actpass\r\na=mid:0\r\na=sendrecv\r\na=rtpmap:111 opus/48000/2\r\n";
        command_tx
            .send(Command::RequestVoiceAccount {
                request: VoiceProvisionRequest::webrtc(offer, "local", None),
            })
            .await?;

        // The features fetch is the terminating condition; the arrival push,
        // had there been one, would have been enqueued before it.
        let mut features = None;
        let mut named_a_backend = false;
        let deadline = whole_wait();
        while features.is_none() {
            let event = tokio::time::timeout_at(deadline, event_rx.recv())
                .await?
                .ok_or("client event stream ended early")?;
            match event {
                Event::SimulatorFeatures(reply) => features = Some(reply.as_ref().clone()),
                Event::RequiredVoiceVersion(_version) => named_a_backend = true,
                _other => {}
            }
        }
        let features = features.ok_or("no SimulatorFeatures")?;
        let extras = features
            .open_sim_extras
            .as_ref()
            .ok_or("an OpenSim-flavoured grid sent no OpenSimExtras")?;
        assert_eq!(extras.map_server_url.as_ref(), Some(&login_uri));
        assert_eq!(extras.currency_base_uri.as_ref(), Some(&login_uri));
        // The helper *base* is here; the currency **symbol** is not, and that is
        // the shape of a stock OpenSim region rather than an omission. Its
        // extras block carries `currency-base-uri` alone, and its login service
        // emits `currency` only `if (currency != String.Empty)` — the default
        // being empty. So a viewer against a grid nobody configured falls back
        // to its own symbol (`OS$` in Firestorm), and asserting `L$` here, as
        // this test did until the flavour decided the symbol, was asserting a
        // Second Life answer from an OpenSim-flavoured grid.
        assert_eq!(extras.currency, None);
        assert_eq!(features.voice_server_type, None);
        assert!(!named_a_backend, "OpenSim sends no RequiredVoiceVersion");

        // A stock OpenSim region offers no voice capability at all — the seed
        // refuses `ProvisionVoiceAccountRequest`, `ParcelVoiceInfoRequest` and
        // `VoiceSignalingRequest` (`seed-capabilities`, 2026-10-04) — so the
        // request above has nowhere to go, rather than being refused by a POST.
        let caps = tokio::time::timeout(WAIT, caps_rx.wait_for(|map| !map.is_empty()))
            .await?
            .map_err(|_closed| "no capability map")?
            .clone();
        for refused in [
            "ProvisionVoiceAccountRequest",
            "ParcelVoiceInfoRequest",
            "VoiceSignalingRequest",
        ] {
            assert!(
                !caps.contains_key(refused),
                "an OpenSim-flavoured grid granted {refused}"
            );
        }

        drop(command_tx);
        run.abort();
        Ok(())
    }

    /// **A report on a grid without the report capabilities goes over UDP.**
    /// A stock OpenSim grants neither `SendUserReport` nor
    /// `SendUserReportWithScreenshot` (`seed-capabilities`, 2026-10-04); the
    /// client used to drop the report, where the reference viewer files it as
    /// the UDP `UserReport`.
    #[tokio::test]
    async fn a_report_without_the_capabilities_goes_over_udp() -> Result<(), TestError> {
        let (_grid, client, agent) =
            connect_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        let mut server_events = agent.events();
        let LiveSession {
            events: _event_rx,
            commands: command_tx,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        let report = sl_proto::AbuseReport {
            report_type: sl_proto::AbuseReportType::Complaint,
            category: 66,
            position: sl_types::lsl::Vector {
                x: 128.0,
                y: 64.0,
                z: 22.0,
            },
            check_flags: 0,
            screenshot_id: sl_proto::Uuid::nil(),
            object_id: sl_types::key::ObjectKey::from(sl_proto::Uuid::from_u128(0x22)),
            abuser_id: sl_proto::Uuid::from_u128(0x33),
            abuse_region_name: None,
            abuse_region_id: sl_proto::Uuid::nil(),
            summary: "Griefing".to_owned(),
            details: "Detail".to_owned(),
            version_string: "7.1 Lnx".to_owned(),
        };
        command_tx
            .send(Command::SendAbuseReportViaCaps {
                report: Box::new(report),
                screenshot: None,
            })
            .await?;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, server_events.recv()).await??;
            if let ServerEvent::AbuseReportReceived(received) = &event {
                assert_eq!(received.summary, "Griefing");
                break;
            }
        }

        drop(command_tx);
        run.abort();
        Ok(())
    }

    /// **A material edit on a grid without PBR overrides is reported, not
    /// dropped.** A stock OpenSim grants no `ModifyMaterialParams`
    /// (`seed-capabilities`, 2026-10-04); the client used to send the edit
    /// nowhere and say nothing, so a material editor's change just vanished.
    #[tokio::test]
    async fn a_material_edit_without_the_capability_is_reported() -> Result<(), TestError> {
        let (_grid, mut client, _agent) =
            connect_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        client.set_diagnostics(true);
        let LiveSession {
            events: _event_rx,
            commands: command_tx,
            diagnostics: mut diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        command_tx
            .send(Command::ModifyMaterialParams {
                updates: Vec::new(),
            })
            .await?;
        let deadline = whole_wait();
        loop {
            let diagnostic = tokio::time::timeout_at(deadline, diag_rx.recv())
                .await?
                .ok_or("the diagnostics stream ended early")?;
            if let sl_proto::Diagnostic::ExpectedReplyMissing { request, .. } = diagnostic
                && request == "ModifyMaterialParams"
            {
                break;
            }
        }

        drop(command_tx);
        run.abort();
        Ok(())
    }

    /// **Experience, voice and AIS3 commands on a grid without their
    /// capabilities are reported, not dropped.** A stock OpenSim grants none
    /// of them (`seed-capabilities`, 2026-10-04), and none has another road:
    /// the client used to send each nowhere and say nothing, so the
    /// Experiences floater waited for lists that never came. Each is now the
    /// reply that is not coming, naming its capability.
    #[tokio::test]
    async fn commands_without_their_capability_are_reported() -> Result<(), TestError> {
        let (_grid, mut client, _agent) =
            connect_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        client.set_diagnostics(true);
        let LiveSession {
            events: _event_rx,
            commands: command_tx,
            diagnostics: mut diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        let mut expected: BTreeSet<&str> = BTreeSet::new();
        for (command, cap) in [
            (Command::RequestExperiencePermissions, "GetExperiences"),
            (Command::RequestOwnedExperiences, "AgentExperiences"),
            (
                Command::FindExperiences {
                    query: "anything".to_owned(),
                    page: 1,
                },
                "FindExperienceByName",
            ),
            (Command::RequestRegionExperiences, "RegionExperiences"),
            (Command::RequestParcelVoiceInfo, "ParcelVoiceInfoRequest"),
            (
                Command::Ais3FetchItem(sl_proto::InventoryKey::from(sl_proto::Uuid::nil())),
                "InventoryAPIv3",
            ),
        ] {
            command_tx.send(command).await?;
            expected.insert(cap);
        }
        let deadline = whole_wait();
        while !expected.is_empty() {
            let diagnostic = tokio::time::timeout_at(deadline, diag_rx.recv())
                .await?
                .ok_or("the diagnostics stream ended early")?;
            if let sl_proto::Diagnostic::ExpectedReplyMissing { request, .. } = diagnostic {
                expected.remove(request.as_str());
            }
        }

        drop(command_tx);
        run.abort();
        Ok(())
    }

    /// **A grid that does not central-bake says so four times over.**
    ///
    /// Server-side baking is not one advertisement, it is four, and the reason
    /// they are asserted together is that moving fewer than all of them is
    /// *worse than moving none*: a viewer that has decided an avatar is
    /// server-baked and finds no service URL asks for no baked texture at all
    /// (`LLVOAvatar::getImageURL` answers an empty string), so every avatar
    /// stays a cloud with nothing logged. Three of the four are here — the
    /// fourth, the login field itself, is pinned on the raw response in
    /// `http_glue`, because its absence is not something the client re-exposes.
    ///
    /// Both flavours run, because "the OpenSim one withholds it" is only half a
    /// claim: a knob that answered the same on both would pass a test that
    /// checked one side and would still leave the fake grid nobody in
    /// particular.
    #[tokio::test]
    async fn a_client_baking_grid_withholds_every_bake_signal() -> Result<(), TestError> {
        for (imitates, bakes) in [
            (ImitatedGrid::SecondLife, true),
            (ImitatedGrid::OpenSim, false),
        ] {
            let (_grid, client, _agent) =
                connect_configured(vec![RegionConfig::default()], None, imitates).await?;
            let LiveSession {
                events: mut event_rx,
                commands: command_tx,
                capabilities: mut caps_rx,
                run,
                ..
            } = LiveSession::spawn(client);

            // The region handshake and the agent's own appearance both arrive
            // in the arrival burst; neither is requested, so this reads the
            // stream until it has both rather than asking for either.
            let mut protocols = None;
            let mut appearance = None;
            let deadline = whole_wait();
            while protocols.is_none() || appearance.is_none() {
                let event = tokio::time::timeout_at(deadline, event_rx.recv())
                    .await?
                    .ok_or("client event stream ended early")?;
                match event {
                    Event::RegionInfoHandshake(identity) => {
                        protocols = Some(identity.region_protocols);
                    }
                    Event::AvatarAppearance(record) => appearance = Some(*record),
                    _other => {}
                }
            }
            let protocols = protocols.ok_or("no region identity")?;
            let appearance = appearance.ok_or("no appearance")?;

            // (1) `RegionProtocols` bit 0, which the reference viewer reads as
            // `getCentralBakeVersion()` — what decides whether the agent bakes
            // and uploads its *own* appearance.
            assert_eq!(
                protocols & sl_fake_grid::REGION_PROTOCOL_SERVER_BAKES != 0,
                bakes,
                "a grid imitating {imitates:?} claimed central baking = {}",
                protocols & sl_fake_grid::REGION_PROTOCOL_SERVER_BAKES != 0
            );
            // The other bit in that field is Bakes on Mesh, an OpenSim
            // extension that rides along and is not the bake policy's.
            assert_eq!(
                protocols & sl_fake_grid::REGION_PROTOCOL_BAKES_ON_MESH != 0,
                imitates == ImitatedGrid::OpenSim
            );

            // (2) the per-avatar `AppearanceData` block, which is
            // `setIsUsingServerBakes(appearance_version > 0)`. Absent, not
            // zeroed: OpenSim writes no block at all.
            assert_eq!(appearance.appearance_version.is_some(), bakes);
            assert_eq!(appearance.cof_version.is_some(), bakes);
            assert_eq!(appearance.appearance_flags.is_some(), bakes);
            // What the avatar *looks* like is the same either way — both grids
            // publish baked ids, they disagree only about how to fetch them.
            assert!(!appearance.visual_params.is_empty());
            assert!(
                appearance
                    .texture_entry
                    .texture_id(sl_proto::avatar_texture::UPPER_BAKED)
                    .is_some()
            );

            // (3) the `UpdateAvatarAppearance` capability — the POST that
            // triggers a central bake. A viewer that finds none bakes locally.
            let caps = tokio::time::timeout(WAIT, caps_rx.wait_for(|map| !map.is_empty()))
                .await?
                .map_err(|_closed| "no capability map")?
                .clone();
            assert_eq!(caps.contains_key("UpdateAvatarAppearance"), bakes);
            // A neighbouring upload cap is still there on both, so the check
            // above is about this capability and not about the seed grant.
            // (Not `UploadBakedTexture`: aditi refuses it, so the
            // Second-Life-flavoured grid does too.)
            assert!(caps.contains_key("NewFileAgentInventory"));

            drop(command_tx);
            run.abort();
        }
        Ok(())
    }

    #[tokio::test]
    async fn two_grids_run_in_parallel() -> Result<(), TestError> {
        let (first_grid, first_client, _first_agent) = connect().await?;
        let (second_grid, second_client, _second_agent) = connect().await?;
        assert_ne!(first_grid.http_port(), second_grid.http_port());
        assert!(first_client.agent_id().is_some());
        assert!(second_client.agent_id().is_some());
        Ok(())
    }

    /// The teleport events one request produced, up to and including the one
    /// that ended it: what a test of a grid's teleport *shape* compares.
    #[derive(Debug, Default, PartialEq)]
    struct TeleportTrace {
        /// The flags of each `TeleportStart` seen.
        starts: Vec<u32>,
        /// The progress lines, in order.
        progress: Vec<String>,
        /// The flags of the `TeleportLocal`, for a local teleport.
        local: Option<u32>,
        /// The reason and alert of the failure, for a refused one.
        failed: Option<(String, Option<sl_proto::AlertInfo>)>,
        /// Whether the agent changed region.
        moved: bool,
    }

    /// Collects the teleport events up to the one that ends the teleport: a
    /// `TeleportLocal`, a failure, or the arrival in another region.
    async fn teleport_trace(running: &mut Running) -> Result<TeleportTrace, TestError> {
        let mut trace = TeleportTrace::default();
        running
            .wait_for(|event| match event {
                Event::TeleportStarted { flags } => {
                    trace.starts.push(flags.0);
                    None
                }
                Event::TeleportProgress { message, .. } => {
                    trace.progress.push(message.clone());
                    None
                }
                Event::TeleportLocal { flags, .. } => {
                    trace.local = Some(flags.0);
                    Some(())
                }
                Event::TeleportFailed { reason, alert_info } => {
                    trace.failed = Some((reason.clone(), alert_info.clone()));
                    Some(())
                }
                Event::RegionChanged { .. } => {
                    trace.moved = true;
                    Some(())
                }
                _ => None,
            })
            .await?;
        Ok(trace)
    }

    /// Asks for a teleport to `position` in the region `handle`.
    async fn teleport_to(
        running: &Running,
        handle: sl_client_tokio::RegionHandle,
        position: RegionCoordinates,
    ) -> Result<(), TestError> {
        running
            .commands
            .send(Command::Teleport {
                region_handle: handle,
                position,
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.5,
                },
            })
            .await?;
        Ok(())
    }

    /// The `VIA_LOCATION` flag every location teleport carries.
    const VIA_LOCATION: u32 = sl_client_tokio::TeleportFlags::VIA_LOCATION;

    /// OpenSim's teleports, as measured on the local grid (2026-10-07): a
    /// local one carries the request's flags and nothing more, an inter-region
    /// one is narrated by no progress line at all, and a refusal is a UDP
    /// sentence sent *instead of* a `TeleportStart`, with no alert.
    #[tokio::test]
    async fn an_open_sim_grid_narrates_nothing_and_refuses_without_starting()
    -> Result<(), TestError> {
        let mut running = start_configured(
            vec![RegionConfig::default(), east_region()],
            None,
            ImitatedGrid::OpenSim,
        )
        .await?;
        let home = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no home region")?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;

        teleport_to(&running, home, RegionCoordinates::new(100.0, 100.0, 30.0)).await?;
        assert_eq!(
            teleport_trace(&mut running).await?,
            TeleportTrace {
                starts: vec![VIA_LOCATION],
                local: Some(VIA_LOCATION),
                ..TeleportTrace::default()
            }
        );

        teleport_to(
            &running,
            sl_client_tokio::RegionHandle::from_grid(2000, 2000),
            RegionCoordinates::new(128.0, 128.0, 30.0),
        )
        .await?;
        assert_eq!(
            teleport_trace(&mut running).await?,
            TeleportTrace {
                failed: Some((
                    "The region you tried to teleport to was not found".to_owned(),
                    None
                )),
                ..TeleportTrace::default()
            }
        );

        teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
        assert_eq!(
            teleport_trace(&mut running).await?,
            TeleportTrace {
                starts: vec![VIA_LOCATION],
                moved: true,
                ..TeleportTrace::default()
            }
        );
        Ok(())
    }

    /// Second Life's local teleport adds `WITHIN_REGION` to the request's
    /// flags and states a look-at of its own: the unit vector from the landing
    /// position towards the region's origin, whatever was asked for.
    #[tokio::test]
    async fn a_second_life_local_teleport_is_flagged_within_the_region() -> Result<(), TestError> {
        let mut running = start().await?;
        let home = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no home region")?;
        teleport_to(&running, home, RegionCoordinates::new(128.0, 128.0, 64.0)).await?;
        let (look_at, flags) = running
            .wait_for(|event| match event {
                Event::TeleportLocal { look_at, flags, .. } => Some((look_at.clone(), flags.0)),
                _ => None,
            })
            .await?;
        assert_eq!(
            flags,
            VIA_LOCATION | sl_client_tokio::TeleportFlags::WITHIN_REGION
        );
        let expected = [-128.0_f32 / 192.0, -128.0 / 192.0, -64.0 / 192.0];
        for (got, wanted) in [look_at.x, look_at.y, look_at.z].into_iter().zip(expected) {
            assert!(
                (got - wanted).abs() < 1.0e-5,
                "look-at {look_at:?} is not towards the region origin"
            );
        }
        Ok(())
    }

    /// Where the tests below set home.
    const HOME_AT: (f32, f32, f32) = (100.0, 90.0, 25.0);

    /// Sets home at [`HOME_AT`] with the client's own command.
    async fn set_home(running: &Running) -> Result<(), TestError> {
        let (x, y, z) = HOME_AT;
        running
            .commands
            .send(Command::SetStartLocation {
                slot: sl_client_tokio::StartLocationSlot::Home,
                position: RegionCoordinates::new(x, y, z),
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            })
            .await?;
        Ok(())
    }

    /// The test account, made an estate manager: OpenSim lets one set home
    /// anywhere in the region.
    fn manager() -> AccountConfig {
        AccountConfig::new("Test", "User", "password").estate_manager()
    }

    /// **Set Home takes the `HomeLocation` capability where a region grants
    /// it**, as the reference does, and the client reads the answer each grid
    /// gives (`book/src/gridspec/teleport.md` § Home and landmarks): Second
    /// Life refuses a resident on land it does not own, echoing the position,
    /// with the keyed `HomeLocationLimits` alert beside it; OpenSim stores an
    /// estate manager's and says so in the keyed `HomePositionSet`. Nothing
    /// goes over UDP.
    #[tokio::test]
    async fn set_home_takes_the_capability_and_reads_its_answer() -> Result<(), TestError> {
        let (x, y, z) = HOME_AT;
        let at = Some(RegionCoordinates::new(x, y, z));
        for (imitates, account, success, key) in [
            (
                ImitatedGrid::SecondLife,
                AccountConfig::new("Test", "User", "password"),
                false,
                "HomeLocationLimits",
            ),
            (ImitatedGrid::OpenSim, manager(), true, "HomePositionSet"),
        ] {
            let mut running =
                start_as(account, vec![RegionConfig::default()], imitates, None).await?;
            let mut server_events = running.agent.events();
            set_home(&running).await?;
            let (mut answer, mut keyed) = (None, false);
            running
                .wait_until("the answer and the alert", |event| {
                    match event {
                        Event::HomeLocationAnswered(read) => answer = Some(read.clone()),
                        Event::AlertMessage { alert_info, .. } => {
                            keyed = alert_info.iter().any(|info| info.message == key);
                        }
                        _ => {}
                    }
                    answer.is_some() && keyed
                })
                .await?;
            assert_eq!(
                answer,
                Some(sl_proto::HomeLocationAnswer {
                    success,
                    position: at,
                }),
                "{imitates:?}"
            );
            while let Ok(event) = server_events.try_recv() {
                assert!(
                    !matches!(event, ServerEvent::SetStartLocation { .. }),
                    "{imitates:?}: Set Home went over UDP beside the capability"
                );
            }
        }
        Ok(())
    }

    /// **Without the capability, Set Home goes over UDP**, as the reference
    /// falls back to, and is answered with the agent alert alone.
    #[tokio::test]
    async fn set_home_without_the_capability_goes_over_udp() -> Result<(), TestError> {
        let region = RegionConfig {
            withheld_caps: vec!["HomeLocation".to_owned()],
            ..RegionConfig::default()
        };
        let mut running = start_as(manager(), vec![region], ImitatedGrid::OpenSim, None).await?;
        let mut server_events = running.agent.events();
        set_home(&running).await?;
        running
            .wait_until("the agent alert", |event| {
                assert!(
                    !matches!(event, Event::HomeLocationAnswered(_)),
                    "a capability the region withholds answered"
                );
                matches!(event, Event::AgentAlertMessage { message, .. }
                    if message == "Home position set.")
            })
            .await?;
        let deadline = whole_wait();
        loop {
            let event = tokio::time::timeout_at(deadline, server_events.recv()).await??;
            if matches!(event, ServerEvent::SetStartLocation { .. }) {
                break;
            }
        }
        Ok(())
    }

    /// **A home teleport goes where home was set**, and to the start region's
    /// centre while none is, named as each grid names it: Second Life's kind
    /// line and its kind alone, OpenSim's kind with `SET_LAST_TO_TARGET` and
    /// no line.
    #[tokio::test]
    async fn a_home_teleport_lands_where_home_was_set() -> Result<(), TestError> {
        let (x, y, z) = HOME_AT;
        for (imitates, account, flags, lines, lands) in [
            (
                ImitatedGrid::SecondLife,
                AccountConfig::new("Test", "User", "password"),
                0x20,
                vec!["sending_home".to_owned()],
                RegionCoordinates::new(128.0, 128.0, 30.0),
            ),
            (
                ImitatedGrid::OpenSim,
                manager(),
                0x22,
                Vec::new(),
                RegionCoordinates::new(x, y, z),
            ),
        ] {
            let mut running =
                start_as(account, vec![RegionConfig::default()], imitates, None).await?;
            set_home(&running).await?;
            running
                .wait_for(|event| matches!(event, Event::HomeLocationAnswered(_)).then_some(()))
                .await?;
            running
                .commands
                .send(Command::TeleportViaLandmark { landmark: None })
                .await?;
            let mut said = Vec::new();
            let (position, local_flags) = running
                .wait_for(|event| match event {
                    Event::TeleportProgress { message, .. } => {
                        said.push(message.clone());
                        None
                    }
                    Event::TeleportLocal {
                        position, flags, ..
                    } => Some((*position, flags.0)),
                    _ => None,
                })
                .await?;
            assert_eq!(position, lands, "{imitates:?}");
            assert_eq!(local_flags, flags, "{imitates:?}");
            assert_eq!(said, lines, "{imitates:?}");
        }
        Ok(())
    }

    /// A cancel on the heels of its request, as each grid was measured
    /// answering it: Second Life abandons the teleport and reports it failed
    /// as `TPCancelled`; OpenSim moves the agent regardless.
    #[tokio::test]
    async fn a_cancelled_teleport_ends_as_each_grid_ends_it() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut running =
                start_configured(vec![RegionConfig::default(), east_region()], None, imitates)
                    .await?;
            let east = running
                ._grid
                .region_handle("Fake Region East")
                .ok_or("no east region")?;
            teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
            running.commands.send(Command::CancelTeleport).await?;
            let trace = teleport_trace(&mut running).await?;
            match imitates {
                ImitatedGrid::SecondLife => {
                    assert_eq!(
                        trace.failed,
                        Some((
                            "Teleport cancelled.".to_owned(),
                            Some(sl_proto::AlertInfo {
                                message: "TPCancelled".to_owned(),
                                extra_params: String::new(),
                            })
                        )),
                        "{trace:?}"
                    );
                    assert!(!trace.moved);
                    // The grid really did stay put: the next teleport starts
                    // from the same region and goes through.
                    teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
                    assert!(teleport_trace(&mut running).await?.moved);
                }
                ImitatedGrid::OpenSim => {
                    assert!(trace.moved, "{trace:?}");
                    assert_eq!(trace.failed, None);
                }
            }
        }
        Ok(())
    }

    /// A region rated above the agent's maturity preference: Second Life
    /// refuses a location teleport into it, after narrating the whole
    /// teleport, with `RegionTPAccessBlocked` and the region's rating in the
    /// alert's parameters. OpenSim has no such check and lets the agent in.
    #[tokio::test]
    async fn a_region_above_the_maturity_preference_is_refused_only_on_second_life()
    -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut running = start_configured(
                vec![
                    RegionConfig::default(),
                    RegionConfig {
                        maturity: sl_proto::Maturity::Mature,
                        ..east_region()
                    },
                ],
                None,
                imitates,
            )
            .await?;
            let east = running
                ._grid
                .region_handle("Fake Region East")
                .ok_or("no east region")?;
            running
                .commands
                .send(Command::SetAgentPreferences(Box::new(
                    sl_client_tokio::AgentPreferences {
                        max_access_pref: Some("PG".to_owned()),
                        ..sl_client_tokio::AgentPreferences::default()
                    },
                )))
                .await?;
            running
                .wait_for(|event| {
                    matches!(event, Event::AgentPreferences(preferences)
                        if preferences.max_access_pref.as_deref() == Some("PG"))
                    .then_some(())
                })
                .await?;
            teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
            let trace = teleport_trace(&mut running).await?;
            match imitates {
                ImitatedGrid::SecondLife => {
                    assert_eq!(trace.starts, [VIA_LOCATION]);
                    assert_eq!(trace.progress, ["resolving", "Sending to destination."]);
                    let (reason, alert) = trace.failed.ok_or("the teleport was not refused")?;
                    assert!(reason.contains("maturity Rating"), "{reason}");
                    let alert = alert.ok_or("the refusal carried no alert")?;
                    assert_eq!(alert.message, "RegionTPAccessBlocked");
                    assert!(
                        alert
                            .extra_params
                            .contains("<key>_region_access</key><integer>21</integer>"),
                        "{}",
                        alert.extra_params
                    );
                }
                ImitatedGrid::OpenSim => {
                    assert!(trace.moved, "{trace:?}");
                    assert_eq!(trace.progress, Vec::<String>::new());
                }
            }
        }
        Ok(())
    }

    /// The agent's stored maturity preference can be read on both flavours,
    /// though only OpenSim answers the capability's empty POST. Second Life
    /// refuses it, so the session answers with the preference the login
    /// response stated, not the General rating the arrival's
    /// `AgentStateUpdate` names.
    #[tokio::test]
    async fn the_stored_preferences_are_read_on_both_flavours() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut running =
                start_configured(vec![RegionConfig::default()], None, imitates).await?;
            if imitates == ImitatedGrid::SecondLife {
                running
                    .wait_until("the General rating pushed on arrival", |event| {
                        matches!(event, Event::AgentStateUpdate {
                            preferences: Some(preferences),
                            ..
                        } if preferences.max_access_pref.as_deref() == Some("PG"))
                    })
                    .await?;
            }
            running
                .commands
                .send(Command::RequestAgentPreferences)
                .await?;
            let mut read = None;
            running
                .wait_until("the preferences read", |event| match event {
                    Event::AgentPreferences(preferences) => {
                        read = Some(preferences.clone());
                        true
                    }
                    _ => false,
                })
                .await?;
            let read = read.ok_or("no preferences were read")?;
            // Second Life starts the store from the account's entitlement, the
            // default account's Adult; OpenSim from its Moderate default.
            // Only OpenSim's answer is the whole set.
            let (stored, language) = match imitates {
                ImitatedGrid::SecondLife => ("A", None),
                ImitatedGrid::OpenSim => ("M", Some("en-us")),
            };
            assert_eq!(
                read.max_access_pref.as_deref(),
                Some(stored),
                "{imitates:?}"
            );
            assert_eq!(read.language.as_deref(), language, "{imitates:?}");
        }
        Ok(())
    }

    /// A distant second region for the teleport tests: ten regions east, so
    /// the hop is a genuine teleport (no neighbour adjacency) rather than a
    /// crossing.
    fn east_region() -> RegionConfig {
        RegionConfig {
            name: "Fake Region East".to_owned(),
            grid_x: 1010,
            grid_y: 1000,
            simulator_version: Some(EAST_VERSION.to_owned()),
            ..RegionConfig::default()
        }
    }

    /// The simulator version the distant region reports, unlike the home
    /// region's stock one.
    const EAST_VERSION: &str = "Fake East Simulator 2.0";

    /// The full inter-region teleport over the loopback: the client's own
    /// `TeleportLocationRequest` is answered with the teleport screen, the
    /// progress keys, and a `TeleportFinish` naming the destination handle,
    /// address and seed — with **nothing** announcing that destination before
    /// the finish, as on a real grid. The client opens the destination circuit
    /// itself and lands with a world-resetting `RegionChanged`, the
    /// destination's handshake and world burst follow, and the source session
    /// is retired.
    #[tokio::test]
    async fn inter_region_teleport_over_loopback() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), east_region()]).await?;
        let dest_handle = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        let source = running.agent.clone();
        let mut teleports = running._grid.teleports();
        let source_seq = source.session_seq().await;

        running
            .commands
            .send(Command::Teleport {
                region_handle: dest_handle,
                position: RegionCoordinates::new(64.0, 32.0, 25.0),
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            })
            .await?;

        // The teleport screen, then the progress keys the viewer localises.
        running
            .wait_for(|event| matches!(event, Event::TeleportStarted { .. }).then_some(()))
            .await?;
        // The destination's `RegionHandshake` only arrives once the client has
        // opened its circuit, which it does on the finish — but the client is
        // quick about it, so the name is collected across the whole sequence
        // rather than waited for at one point.
        let mut handshakes = Vec::new();
        let mut progress = Vec::new();
        // Every simulator the client was handed a seed for before the finish.
        // Nothing announces the destination ahead of it (see
        // `sl_fake_grid::teleport`), so the finish is where the client first
        // learns the destination's address, and this list must not contain it.
        let mut seeded = Vec::new();
        let (finished_handle, dest_sim) = running
            .wait_for(|event| match event {
                Event::TeleportProgress { message, .. } => {
                    progress.push(message.clone());
                    None
                }
                Event::RegionInfoHandshake(identity) => {
                    handshakes.push(identity.sim_name.as_ref().map(ToString::to_string));
                    None
                }
                Event::NeighborSeed { sim, .. } => {
                    seeded.push(*sim);
                    None
                }
                Event::TeleportFinished {
                    region_handle, sim, ..
                } => Some((*region_handle, *sim)),
                _ => None,
            })
            .await?;
        // The two lines Second Life narrates a location teleport with (aditi,
        // 2026-10-07): a key, then a sentence that is not one.
        assert_eq!(progress, ["resolving", "Sending to destination."]);
        assert!(dest_sim.ip().is_loopback());
        assert_eq!(finished_handle, dest_handle);
        assert!(
            !seeded.contains(&dest_sim),
            "the teleport destination {dest_sim} was seeded before the finish, so the client \
             cannot tell it from a neighbour it was already holding — seeded: {seeded:?}"
        );

        let (changed_handle, world_reset) = running
            .wait_for(|event| match event {
                Event::RegionChanged {
                    region_handle,
                    world_reset,
                    ..
                } => Some((*region_handle, *world_reset)),
                Event::RegionInfoHandshake(identity) => {
                    handshakes.push(identity.sim_name.as_ref().map(ToString::to_string));
                    None
                }
                _ => None,
            })
            .await?;
        assert_eq!(changed_handle, dest_handle);
        // Ten regions east, and nothing handed the client that region before
        // the finish: the destination is neither adjacent nor already a child
        // circuit, so the world the agent left is thrown away rather than
        // re-based. This is the flag every `WorldScoped` store's purge hangs
        // off — see the roadmap task `viewer-teleport-never-resets-the-world`
        // for the sessions that reported `false` here because this grid
        // announced the destination first.
        assert!(
            world_reset,
            "a distant teleport to an unannounced region resets the world"
        );
        // The same reach, as the arrival states it: what the camera framed is
        // gone with the world, so this is the one arrival that resets it
        // (viewer-camera-reset-on-distant-teleport).
        let arrival = running
            .wait_for(|event| match event {
                Event::AgentArrived { arrival, .. } => Some(*arrival),
                _ => None,
            })
            .await?;
        assert_eq!(
            arrival,
            Arrival::DistantTeleport,
            "a teleport that threw the world away arrives as the distant reach"
        );
        // The destination's simulator names itself on the confirmation the
        // teleport commits on, as a login's root circuit does.
        // One deadline: the session chatters on, so a wait that restarts per
        // event would never give up on a version that is not coming.
        let mut version = None;
        running
            .wait_until("the destination's simulator version", |event| {
                if let Event::SimulatorVersion(named) = event {
                    version = Some(named.clone());
                }
                version.is_some()
            })
            .await?;
        assert_eq!(
            version.as_deref(),
            Some(EAST_VERSION),
            "the destination's simulator version"
        );

        // The destination greeted the circuit the client opened for the
        // handover, and the arrival world burst follows the promotion.
        if !handshakes.contains(&Some("Fake Region East".to_owned())) {
            running
                .wait_for(|event| match event {
                    Event::RegionInfoHandshake(identity)
                        if identity.sim_name.as_ref().map(ToString::to_string)
                            == Some("Fake Region East".to_owned()) =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await?;
        }
        running
            .wait_for(|event| match event {
                Event::ParcelProperties(parcel) if parcel.local_id.0 == 1 => Some(()),
                _ => None,
            })
            .await?;

        // The grid reports the move; the source is retired, the destination
        // handle is live and hosts the root agent.
        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        assert_eq!(notice.from_seq, source_seq);
        assert_eq!(notice.region_name, "Fake Region East");
        assert_eq!(notice.agent_id, source.agent_id());
        assert!(source.is_closed(), "the source session should be retired");
        let dest = running
            ._grid
            .agent_by_seq(notice.to_seq)
            .await
            .ok_or("destination session missing")?;
        assert!(dest.with_sim(|sim| sim.is_root_agent()).await);
        // Where the request asked, stood on the ground: the region's avatar
        // controller puts an avatar asked for below the ground back on it.
        let arrived = dest.with_sim(|sim| sim.arrival_position().position).await;
        assert_eq!((arrived.x(), arrived.y()), (64.0, 32.0));
        assert!(
            (arrived.z() - (25.0 + sl_fake_grid::AVATAR_CENTRE_ABOVE_GROUND_M)).abs() < 1e-3,
            "{arrived:?}"
        );

        // The new session talks: a simulator chat line reaches the client
        // through the destination circuit.
        dest.with_sim(|sim| {
            sim.send_chat_from_simulator(
                "East",
                sl_proto::ChatSource::System,
                sl_proto::Uuid::nil(),
                ChatType::Normal,
                1,
                sl_proto::Camera::region_center().center,
                "welcome east",
                dest.now(),
            )
        })
        .await?;
        running
            .wait_for(|event| match event {
                Event::ChatReceived(message) if message.message == "welcome east" => Some(()),
                _ => None,
            })
            .await?;
        Ok(())
    }

    /// The test account's agent key, fixed so a region's fixture can make it
    /// the owner of a scripted box.
    fn owner_key() -> sl_types::key::AgentKey {
        sl_types::key::AgentKey::from(uuid::Uuid::from_u128(0x0A11_CE00))
    }

    /// A script that waits for its owner to be in the region, then for it to
    /// leave, reads how many values `llGetObjectDetails` gives for the owner
    /// while it is away, and tells the owner once it is back.
    const OWNER_AWAY_SOURCE: &str = "integer phase;
integer seen = -1;
default
{
    state_entry()
    {
        llSetTimerEvent(0.2);
    }

    timer()
    {
        key owner = llGetOwner();
        integer here = llGetAgentSize(owner) != ZERO_VECTOR;
        if (phase == 0 && here)
        {
            phase = 1;
            llRegionSayTo(owner, 0, \"present\");
        }
        else if (phase == 1 && !here)
        {
            phase = 2;
            seen = llGetListLength(llGetObjectDetails(owner, [OBJECT_POS]));
        }
        else if (phase == 2 && here)
        {
            phase = 3;
            llRegionSayTo(owner, 0, \"away details=\" + (string)seen);
        }
    }
}
";

    /// The start region with one box owned by [`owner_key`], running
    /// [`OWNER_AWAY_SOURCE`].
    fn owner_away_region() -> Result<RegionConfig, TestError> {
        let local_id = sl_proto::RegionLocalObjectId(0x700);
        let key = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(0x7005));
        let asset = sl_proto::AssetKey::from(uuid::Uuid::from_u128(0x7006));
        let mut fixture = sl_fake_grid::RegionFixture::new();
        fixture.world.objects.push(sl_fake_grid::world::box_prim(
            local_id,
            key,
            owner_key(),
            Vector {
                x: 132.0,
                y: 128.0,
                z: 25.5,
            },
            Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        ));
        let item = sl_proto::TaskInventoryItem {
            item_id: sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x7007)),
            parent_task: key,
            asset_id: Some(asset),
            name: "Script".to_owned(),
            ..sl_fake_grid::scenario::stock_script_item()
        };
        let mut contents = sl_fake_grid::world::TaskInventory::stated(1, vec![item.clone()]);
        let _running = contents.running.insert(item.item_id);
        fixture
            .world
            .add_task_inventory(local_id, contents)
            .map_err(|_contents| "the box is not in the region")?;
        let _previous = fixture
            .assets
            .insert(asset, OWNER_AWAY_SOURCE.as_bytes().to_vec());
        Ok(fixture.into_region(RegionConfig::default()))
    }

    /// What a script reads of its owner while the owner stands in the
    /// neighbouring region (`comms/owner-away`): `llGetAgentSize` is zero on
    /// both grids, but OpenSim keeps the owner's child agent in the region
    /// and `llGetObjectDetails` still answers from it, where Second Life
    /// answers nothing.
    async fn owner_away_details(imitates: ImitatedGrid) -> Result<String, TestError> {
        let mut account = AccountConfig::new("Test", "User", "password");
        account.agent_id = Some(owner_key());
        let regions = vec![owner_away_region()?, adjacent_east_region()];
        let mut running = start_as(account, regions, imitates, None).await?;
        let home = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no home region")?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        running
            .wait_for(|event| match event {
                Event::ChatReceived(message) if message.message == "present" => Some(()),
                _ => None,
            })
            .await?;
        teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
        running
            .wait_for(|event| match event {
                Event::AgentArrived { .. } => Some(()),
                _ => None,
            })
            .await?;
        // A second of the script's timer while the owner stands in the
        // neighbour, its child circuit back into the start region open.
        tokio::time::sleep(Duration::from_secs(1)).await;
        teleport_to(&running, home, RegionCoordinates::new(128.0, 128.0, 25.0)).await?;
        let said = running
            .wait_for(|event| match event {
                Event::ChatReceived(message) if message.message.starts_with("away ") => {
                    Some(message.message.clone())
                }
                _ => None,
            })
            .await?;
        // And away again: the start region, a child agent while the owner
        // stood in the neighbour and a root one again since, still answers
        // the owner's next teleport.
        teleport_to(&running, east, RegionCoordinates::new(64.0, 32.0, 25.0)).await?;
        running
            .wait_for(|event| match event {
                Event::AgentArrived { region_handle, .. } if *region_handle == east => Some(()),
                _ => None,
            })
            .await?;
        Ok(said)
    }

    #[tokio::test]
    async fn an_open_sim_script_reads_its_owners_child_agent() -> Result<(), TestError> {
        assert_eq!(
            owner_away_details(ImitatedGrid::OpenSim).await?,
            "away details=1"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_second_life_script_reads_nothing_of_its_owner_away() -> Result<(), TestError> {
        assert_eq!(
            owner_away_details(ImitatedGrid::SecondLife).await?,
            "away details=0"
        );
        Ok(())
    }

    /// The region bordering the start region to the east: the crossing tests'
    /// destination, and — unlike [`east_region`] — close enough that the start
    /// region announces it as a neighbour.
    fn adjacent_east_region() -> RegionConfig {
        RegionConfig {
            name: "Fake Region East".to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_add(1),
            grid_y: RegionConfig::default().grid_y,
            ..RegionConfig::default()
        }
    }

    /// A second bordering region, named apart from [`adjacent_east_region`] so
    /// a grid can serve a neighbour *and* a distant region at once — the
    /// builder refuses two regions with the same name.
    fn next_door_region() -> RegionConfig {
        RegionConfig {
            name: "Fake Region Next Door".to_owned(),
            grid_x: RegionConfig::default().grid_x,
            grid_y: RegionConfig::default().grid_y.saturating_add(1),
            ..RegionConfig::default()
        }
    }

    /// **A neighbour is announced on arrival and streams its own scene.**
    ///
    /// The reason a region across a border is already drawn before you walk
    /// into it, and the precondition for a crossing being a *promotion* rather
    /// than a connection: the moment the agent is rooted, the region tells the
    /// client about the one next door (`EnableSimulator` +
    /// `EstablishAgentCommunication`), the client opens a child circuit, and
    /// that circuit is handed the neighbour's objects and ground — labelled
    /// with the neighbour's handle, not the root region's.
    #[tokio::test]
    async fn a_neighbour_is_announced_and_streams_its_scene() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), adjacent_east_region()]).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        assert_eq!(
            running._grid.neighbours_of("Fake Region"),
            vec!["Fake Region East".to_owned()],
            "an adjacent region is a neighbour"
        );

        // Everything in one pass. The announcement and the burst it triggers
        // are causally ordered, but the messages *within* each are not
        // something a test may assume the order of, and a second wait would
        // consume what the first stepped over.
        let mut announced = None;
        let mut seeded = None;
        let mut ground = false;
        let mut objects = false;
        let mut marked = false;
        running
            .wait_until("the east region announced, seeded and streaming", |event| {
                match event {
                    Event::NeighborDiscovered(info) if info.region_handle == east => {
                        announced = Some(info.sim);
                    }
                    Event::NeighborSeed { sim, .. } => seeded = Some(*sim),
                    Event::TerrainPatch(patch) if patch.region_handle == east => ground = true,
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                        if object.region_handle == east =>
                    {
                        // The neighbour's own content, and no avatar: a child
                        // agent has no body in the region it is only watching.
                        assert_ne!(object.pcode, sl_proto::pcode::AVATAR);
                        objects = true;
                    }
                    Event::GenericMessage(generic) => {
                        marked |= sl_fake_grid::neighbour_marker_region(generic).as_deref()
                            == Some("Fake Region East");
                    }
                    _other => {}
                }
                announced.is_some() && seeded.is_some() && ground && objects && marked
            })
            .await?;
        assert!(announced.is_some_and(|sim| sim.ip().is_loopback()));
        assert_eq!(seeded, announced, "the seed names the announced simulator");
        Ok(())
    }

    /// **An asset id is the whole grid's, not one region's.**
    ///
    /// A viewer fetches every asset over its **root** region's capability,
    /// including ids only another region's content references — the texture of
    /// the neighbour it can see across a border, most obviously. So a texture
    /// declared by the eastern region's fixture alone must be fetchable from
    /// the western region the agent is standing in.
    #[tokio::test]
    async fn an_asset_of_one_region_is_served_by_another() -> Result<(), TestError> {
        // The border fixture's checker is declared by the east region only.
        let marker = sl_fake_grid::fixtures::border::MARKER_TEXTURE;
        let east = sl_fake_grid::fixtures::border::border().into_region(adjacent_east_region());
        let mut running = start_in(vec![RegionConfig::default(), east]).await?;
        assert_eq!(running.region_name.as_deref(), Some("Fake Region"));

        running
            .commands
            .send(Command::FetchTexture {
                texture_id: marker,
                discard_level: sl_proto::j2c::DiscardLevel::FULL,
            })
            .await?;
        let mut bytes = None;
        running
            .wait_until("the neighbour's texture over this region's cap", |event| {
                if let Event::TextureReceived(fetched) = event
                    && fetched.id == marker
                {
                    bytes = Some(fetched.data.clone());
                }
                bytes.is_some()
            })
            .await?;
        let bytes = bytes.ok_or("no texture")?;
        let decoded = sl_texture::decode_j2c(&bytes, sl_proto::j2c::DiscardLevel::FULL)
            .map_err(|error| format!("the neighbour's checker did not decode: {error}"))?;
        assert!(decoded.width > 0 && decoded.height > 0);
        Ok(())
    }

    /// **The grid answers a sit, and the avatar rides its seat.**
    ///
    /// The prerequisite for anything about a *ridden* vehicle: the client's
    /// `AgentRequestSit`, the grid's `AvatarSitResponse`, the client's
    /// completing `AgentSit`, and then the thing that makes it visible — the
    /// avatar's own object update re-sent with the seat's region-local id as
    /// its `ParentID` and a position that is the offset from the seat rather
    /// than a place in the region.
    #[tokio::test]
    async fn the_agent_sits_on_a_prim_and_rides_it() -> Result<(), TestError> {
        let mut running = start().await?;
        let agent_id = running.agent.agent_id();
        let seat = sl_fake_grid::scenario::stock_scripted_object();
        let seat_local = sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID;

        running
            .commands
            .send(Command::Sit {
                target: seat,
                offset: Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        // The response and the avatar's re-rez in one wait: the grid sends them
        // in that order, but nothing about the transport guarantees a client
        // sees them in it, and a second wait would consume the first's.
        let mut answered = None;
        let mut seated = None;
        running
            .wait_until("the sit answered and the avatar aboard", |event| {
                match event {
                    Event::SitResult {
                        sit_object,
                        sit_position,
                        ..
                    } => answered = Some((*sit_object, sit_position.clone())),
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                        if object.full_id.uuid() == agent_id.uuid()
                            && object.parent_id == seat_local =>
                    {
                        seated = Some(object.motion.position.clone());
                    }
                    _other => {}
                }
                answered.is_some() && seated.is_some()
            })
            .await?;
        let answered = answered.ok_or("no sit response")?;
        assert_eq!(answered.0, seat);
        assert_eq!(
            answered.1,
            sl_fake_grid::world::SIT_TARGET_OFFSET,
            "the seat has a sit target, so the click point is not honoured"
        );
        assert_eq!(seated, Some(sl_fake_grid::world::SIT_TARGET_OFFSET));
        assert_eq!(
            running.agent.with_sim(|sim| sim.seated_on()).await,
            Some(seat),
            "the grid knows the agent is on the seat"
        );
        Ok(())
    }

    /// **A border crossing promotes the child circuit, and keeps the world.**
    ///
    /// The whole point of the crossing path next to the teleport one: no
    /// teleport screen, a `RegionChanged` that does *not* reset the world, the
    /// destination rooting the agent where it was told, and — unlike a teleport
    /// — the source circuit still open, now as the child of the region walked
    /// out of.
    #[tokio::test]
    async fn a_border_crossing_promotes_the_child_circuit() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), adjacent_east_region()]).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        let source = running.agent.clone();
        let source_seq = source.session_seq().await;
        let mut crossings = running._grid.crossings();

        // Wait for the neighbour's circuit to be up before crossing, so the
        // test exercises the reuse path rather than the announce-on-the-spot
        // fallback.
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;

        let landing = RegionCoordinates::new(2.0, 128.0, 26.0);
        let walking = Vector {
            x: 3.2,
            y: 0.0,
            z: 0.0,
        };
        let destination = running
            ._grid
            .cross_agent(&source, "Fake Region East", landing, walking)
            .await?;

        let mut changed = None;
        running
            .wait_until("the arrival in the east region", |event| {
                if let Event::RegionChanged {
                    region_handle,
                    world_reset,
                    ..
                } = event
                {
                    changed = Some((*region_handle, *world_reset));
                }
                changed.is_some()
            })
            .await?;
        let (changed, world_reset) = changed.ok_or("no region change")?;
        assert_eq!(changed, east);
        assert!(
            !world_reset,
            "a crossing re-bases the scene it has; it does not throw it away"
        );

        let notice = tokio::time::timeout(WAIT, crossings.recv()).await??;
        assert_eq!(notice.from_seq, source_seq);
        assert_eq!(notice.region_name, "Fake Region East");
        assert_eq!(notice.agent_id, source.agent_id());
        assert_eq!(notice.to_seq, destination.session_seq().await);

        assert!(destination.with_sim(|sim| sim.is_root_agent()).await);
        // Where the crossing landed it, or already come down onto the ground
        // from the few centimetres above it, as the region's avatar controller
        // drops an avatar.
        let arrived = destination
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        assert_eq!((arrived.x(), arrived.y()), (landing.x(), landing.y()));
        assert!(arrived.z() <= landing.z(), "{arrived:?}");
        assert!(
            !source.is_closed(),
            "the region walked out of keeps streaming as a child, unlike a teleport's source"
        );
        assert!(
            !source.with_sim(|sim| sim.is_root_agent()).await,
            "the source demoted itself to a child agent"
        );

        // The promoted circuit talks: a chat line from the destination reaches
        // the client, which is what "the client is rooted there now" means.
        destination
            .with_sim(|sim| {
                sim.send_chat_from_simulator(
                    "East",
                    sl_proto::ChatSource::System,
                    sl_proto::Uuid::nil(),
                    ChatType::Normal,
                    1,
                    sl_proto::Camera::region_center().center,
                    "walked in",
                    destination.now(),
                )
            })
            .await?;
        running
            .wait_until("the destination's chat line", |event| {
                matches!(event, Event::ChatReceived(message) if message.message == "walked in")
            })
            .await?;
        Ok(())
    }

    /// **The region walked into greets the agent again on Second Life, and
    /// says nothing more on OpenSim.**
    ///
    /// Measured on 2026-10-07: aditi's destination sent its `RegionHandshake`
    /// a second time as the child circuit became the root, ahead of the
    /// `AgentMovementComplete`; OpenSim's sent the completion alone. A client
    /// has to take the second handshake for the arrival it is, and must not
    /// need one to arrive.
    #[tokio::test]
    async fn a_crossing_is_greeted_as_the_flavour_greets_it() -> Result<(), TestError> {
        for (imitates, greeted) in [
            (ImitatedGrid::SecondLife, true),
            (ImitatedGrid::OpenSim, false),
        ] {
            let mut running = start_configured(
                vec![RegionConfig::default(), adjacent_east_region()],
                None,
                imitates,
            )
            .await?;
            let east = running
                ._grid
                .region_handle("Fake Region East")
                .ok_or("no east region")?;
            let source = running.agent.clone();
            // The child circuit's own greeting — two of them on Second Life —
            // has to be behind us before the crossing's can be counted.
            running
                .wait_until("the east region's child circuit", |event| match event {
                    Event::GenericMessage(generic) => {
                        sl_fake_grid::neighbour_marker_region(generic).as_deref()
                            == Some("Fake Region East")
                    }
                    _ => false,
                })
                .await?;

            let _destination = running
                ._grid
                .cross_agent(
                    &source,
                    "Fake Region East",
                    RegionCoordinates::new(2.0, 128.0, 26.0),
                    Vector {
                        x: 3.2,
                        y: 0.0,
                        z: 0.0,
                    },
                )
                .await?;
            let mut handshakes = 0_usize;
            let mut arrived = false;
            running
                .wait_until("the arrival in the east region", |event| {
                    match event {
                        Event::RegionInfoHandshake(identity) if identity.region_handle == east => {
                            handshakes = handshakes.saturating_add(1);
                        }
                        Event::RegionChanged { region_handle, .. } if *region_handle == east => {
                            arrived = true;
                        }
                        _other => {}
                    }
                    arrived
                })
                .await?;
            assert_eq!(
                handshakes,
                usize::from(greeted),
                "{imitates:?} greets a crossing {} a handshake",
                if greeted { "with" } else { "without" }
            );
        }
        Ok(())
    }

    /// The two-region border grid a ridden crossing runs on: the same scene
    /// either side, with the vehicle **numbered differently** in each.
    ///
    /// That renumbering is the point. A handover keeps an object's grid-wide
    /// id and gives it the destination's own region-local one, so a rider's
    /// seat has to be re-found rather than merely kept.
    fn ridden_border_grid(ridden: bool) -> Vec<RegionConfig> {
        use sl_fake_grid::fixtures::border::{BorderSide, border, border_with_vehicle};
        // The vehicle (and its rider) start in the west only: the east region
        // receives them at the handover, as a real destination does.
        vec![
            border_with_vehicle(BorderSide::Leaving, ridden).into_region(RegionConfig::default()),
            border().into_region(adjacent_east_region()),
        ]
    }

    /// Sits the agent on the border scene's vehicle and waits for the wire to
    /// show it riding: the sit response, then its own avatar object re-sent
    /// with the vehicle's `ParentID`.
    async fn ride_the_vehicle(running: &mut Running) -> Result<(), TestError> {
        let agent_id = running.agent.agent_id();
        running
            .commands
            .send(Command::Sit {
                target: sl_fake_grid::fixtures::border::VEHICLE_OBJECT,
                offset: Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        running
            .wait_until("the agent aboard the vehicle", |event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object) => {
                    object.full_id.uuid() == agent_id.uuid()
                        && object.parent_id
                            == sl_fake_grid::fixtures::border::BorderSide::Leaving
                                .vehicle_local_id()
                }
                _ => false,
            })
            .await?;
        Ok(())
    }

    /// The vehicle the border scene hands over, as the destination has it:
    /// the same full id under the east region's own local id, with the other
    /// rider aboard when `ridden`.
    fn the_vehicle_crossing(ridden: bool) -> sl_fake_grid::RiddenCrossing {
        use sl_fake_grid::fixtures::border;
        let arriving = border::BorderSide::Arriving;
        let mut leaving = vec![border::BorderSide::Leaving.vehicle_local_id()];
        if ridden {
            leaving.push(border::BorderSide::Leaving.rider_local_id());
        }
        sl_fake_grid::RiddenCrossing {
            vehicle: vec![border::vehicle(arriving).build()],
            riders: if ridden {
                vec![border::rider(arriving)]
            } else {
                Vec::new()
            },
            leaving,
            seat: arriving.vehicle_local_id(),
        }
    }

    /// The instant a grid-side send is stamped with. The sessions here run on
    /// the system clock, so this is that clock.
    fn sim_now() -> std::time::Instant {
        std::time::Instant::now()
    }

    /// Waits for both halves of a handover: the region being left forgetting
    /// the vehicle, and the destination showing the agent aboard its own copy.
    ///
    /// **In one pass, because the two halves come from two different
    /// simulators.** UDP is ordered per circuit and says nothing across
    /// circuits, so the kill on the source and the re-seat on the destination
    /// may be seen in either order — and a wait for one would consume the
    /// other on its way past.
    async fn wait_for_the_handover(
        running: &mut Running,
        destination_region: sl_client_tokio::RegionHandle,
    ) -> Result<(), TestError> {
        use sl_fake_grid::fixtures::border;
        let agent_id = running.agent.agent_id();
        let mut left = false;
        let mut arrived = false;
        running
            .wait_until("the vehicle handed over the border", |event| {
                match event {
                    Event::ObjectRemoved { local_id, .. } => {
                        left |= local_id.id() == border::BorderSide::Leaving.vehicle_local_id();
                    }
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object) => {
                        arrived |= object.full_id.uuid() == agent_id.uuid()
                            && object.region_handle == destination_region
                            && object.parent_id == border::BorderSide::Arriving.vehicle_local_id();
                    }
                    _other => {}
                }
                left && arrived
            })
            .await?;
        Ok(())
    }

    /// **An avatar riding a vehicle crosses the border with it.**
    ///
    /// The case that actually breaks in the wild. Everything about the seat is
    /// renumbered at the border — the vehicle's region-local id is the
    /// destination's, not the source's — while the client's own seat, which is
    /// keyed by the object's grid-wide id, must come through untouched, along
    /// with the sit-implied script permissions a stand would drop.
    #[tokio::test]
    async fn a_seated_avatar_crosses_with_its_vehicle() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::border;
        let mut running = start_in(ridden_border_grid(false)).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;
        ride_the_vehicle(&mut running).await?;

        let source = running.agent.clone();
        let destination = running
            ._grid
            .cross_vehicle(
                &source,
                "Fake Region East",
                RegionCoordinates::new(border::MARKER_X, border::MARKER_Y, border::MARKER_Z),
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                the_vehicle_crossing(false),
            )
            .await?;

        // The vehicle left one region and the rider is aboard the other's copy:
        // same object, the other region's local id.
        wait_for_the_handover(&mut running, east).await?;
        assert_ne!(
            border::BorderSide::Arriving.vehicle_local_id(),
            border::BorderSide::Leaving.vehicle_local_id(),
            "the seat is renumbered at the border, or this proves nothing"
        );
        assert_eq!(
            destination.with_sim(|sim| sim.seated_on()).await,
            Some(border::VEHICLE_OBJECT),
            "the destination inherited the sit rather than believing the agent stood up"
        );
        assert!(
            !source.is_closed(),
            "the region the vehicle left is still a neighbour"
        );
        Ok(())
    }

    /// **The other riders come too, and are re-seated on the same vehicle.**
    ///
    /// One rider proves a seat was re-found; two prove the *right* one was.
    #[tokio::test]
    async fn other_riders_cross_on_the_same_vehicle() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::border;
        let mut running = start_in(ridden_border_grid(true)).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        // The other rider starts aboard the western vehicle; the east region
        // only receives the two of them at the handover.
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;
        ride_the_vehicle(&mut running).await?;

        let source = running.agent.clone();
        let _destination = running
            ._grid
            .cross_vehicle(
                &source,
                "Fake Region East",
                RegionCoordinates::new(border::MARKER_X, border::MARKER_Y, border::MARKER_Z),
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                the_vehicle_crossing(true),
            )
            .await?;

        // Both riders arrive aboard the destination's copy of the vehicle.
        let agent_id = running.agent.agent_id();
        let mut left = false;
        let mut arrived = false;
        let mut rider_arrived = false;
        running
            .wait_until("both riders aboard the destination's vehicle", |event| {
                match event {
                    Event::ObjectRemoved { local_id, .. } => {
                        left |= local_id.id() == border::BorderSide::Leaving.vehicle_local_id();
                    }
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object) => {
                        let aboard = object.region_handle == east
                            && object.parent_id == border::BorderSide::Arriving.vehicle_local_id();
                        arrived |= aboard && object.full_id.uuid() == agent_id.uuid();
                        rider_arrived |= aboard
                            && object.local_id == border::BorderSide::Arriving.rider_local_id();
                    }
                    _other => {}
                }
                left && arrived && rider_arrived
            })
            .await?;
        Ok(())
    }

    /// **On OpenSim the vehicle crosses first, and the riders arrive seated.**
    ///
    /// Measured by `seated-crossing` on the local OpenSim (2026-10-28): the
    /// destination streams the vehicle down the child circuit ahead of the
    /// `CrossedRegion`, and the first thing it says of each rider has it
    /// aboard its own copy — there is no moment a rider stands.
    #[tokio::test]
    async fn on_opensim_the_vehicle_crosses_ahead_of_its_riders() -> Result<(), TestError> {
        a_vehicle_crosses_as_the_grid_hands_it_over(ImitatedGrid::OpenSim, true).await
    }

    /// **On Second Life the vehicle follows the crossing, and the riders
    /// still arrive seated.**
    ///
    /// Measured by `seated-crossing` on aditi (2026-10-28): the vehicle comes
    /// after the `CrossedRegion`, with the rider's arrival, and the rider is
    /// never sent standing.
    #[tokio::test]
    async fn on_second_life_the_vehicle_arrives_with_its_riders() -> Result<(), TestError> {
        a_vehicle_crosses_as_the_grid_hands_it_over(ImitatedGrid::SecondLife, false).await
    }

    /// The body of the two tests above: a ridden crossing on a grid imitating
    /// `imitates`, whose vehicle reaches the region entered before the
    /// crossing exactly when `vehicle_first`.
    async fn a_vehicle_crosses_as_the_grid_hands_it_over(
        imitates: ImitatedGrid,
        vehicle_first: bool,
    ) -> Result<(), TestError> {
        use sl_fake_grid::fixtures::border;
        let mut running = start_configured(ridden_border_grid(true), None, imitates).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;
        ride_the_vehicle(&mut running).await?;

        let source = running.agent.clone();
        let _destination = running
            ._grid
            .cross_vehicle(
                &source,
                "Fake Region East",
                RegionCoordinates::new(border::MARKER_X, border::MARKER_Y, border::MARKER_Z),
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                the_vehicle_crossing(true),
            )
            .await?;

        let agent_id = running.agent.agent_id();
        let aboard = border::BorderSide::Arriving.vehicle_local_id();
        let mut vehicle_before_crossing = None;
        let mut crossed = false;
        let mut own_in_east = Vec::new();
        let mut rider_aboard = false;
        running
            .wait_until("both riders aboard the east region's vehicle", |event| {
                match event {
                    Event::RegionChanged { region_handle, .. } if *region_handle == east => {
                        crossed = true;
                    }
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                        if object.region_handle == east =>
                    {
                        if object.full_id == border::VEHICLE_OBJECT {
                            let _first = vehicle_before_crossing.get_or_insert(!crossed);
                        } else if object.full_id.uuid() == agent_id.uuid() {
                            own_in_east.push(object.parent_id);
                        } else if object.local_id == border::BorderSide::Arriving.rider_local_id() {
                            rider_aboard |= object.parent_id == aboard;
                        }
                    }
                    _other => {}
                }
                crossed && rider_aboard && own_in_east.contains(&aboard)
            })
            .await?;
        assert_eq!(
            vehicle_before_crossing,
            Some(vehicle_first),
            "{imitates:?} streams the vehicle to the region entered {} the crossing",
            if vehicle_first { "before" } else { "after" }
        );
        assert_eq!(
            own_in_east.first(),
            Some(&aboard),
            "the rider is sent seated from the first: {own_in_east:?}"
        );
        Ok(())
    }

    /// **A border is shut to an agent whose maturity preference is below the
    /// next region's rating, on Second Life only.** The region it is in says
    /// so with `RegionEntryAccessBlocked` and the rating, and keeps it; with
    /// the preference raised the same crossing goes through. OpenSim has no
    /// such check.
    #[tokio::test]
    async fn a_rated_neighbour_is_not_crossed_into_below_its_rating() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let rated = RegionConfig {
                maturity: sl_proto::Maturity::Mature,
                ..adjacent_east_region()
            };
            let mut running = start_as(
                AccountConfig::new("Test", "User", "password")
                    .preferred_maturity(sl_proto::Maturity::Pg),
                vec![RegionConfig::default(), rated],
                imitates,
                None,
            )
            .await?;
            let agent = running.agent.clone();
            let landing = RegionCoordinates::new(2.0, 128.0, 26.0);
            let still = Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let crossed = running
                ._grid
                .cross_agent(&agent, "Fake Region East", landing, still.clone())
                .await;
            if imitates == ImitatedGrid::OpenSim {
                let _arrived = crossed?;
                continue;
            }
            assert!(
                matches!(crossed, Err(sl_fake_grid::Error::EntryRefused { .. })),
                "{crossed:?}"
            );
            let alert = running
                .wait_for(|event| match event {
                    Event::RegionChanged { .. } => Some(None),
                    Event::AlertMessage { alert_info, .. } => Some(alert_info.first().cloned()),
                    _ => None,
                })
                .await?
                .ok_or("the agent was moved, or told without a key")?;
            assert_eq!(alert.message, "RegionEntryAccessBlocked");
            assert_eq!(
                alert.parameters(),
                [("_region_access".to_owned(), "21".to_owned())]
            );

            agent
                .with_sim(|sim| {
                    sim.merge_agent_preferences(&sl_proto::AgentPreferences {
                        max_access_pref: Some("M".to_owned()),
                        ..sl_proto::AgentPreferences::default()
                    });
                })
                .await;
            let _arrived = running
                ._grid
                .cross_agent(&agent, "Fake Region East", landing, still)
                .await?;
        }
        Ok(())
    }

    /// An avatar walks over a border; it does not walk across a grid. A region
    /// the agent does not border is refused, and a region policy of
    /// [`NeighbourPolicy::None`] borders nothing at all.
    #[tokio::test]
    async fn a_crossing_is_refused_where_there_is_no_border() -> Result<(), TestError> {
        let running = start_in(vec![RegionConfig::default(), east_region()]).await?;
        assert!(
            running._grid.neighbours_of("Fake Region").is_empty(),
            "ten regions east is not next door"
        );
        let error = running
            ._grid
            .cross_agent(
                &running.agent,
                "Fake Region East",
                RegionCoordinates::new(2.0, 128.0, 26.0),
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await
            .err()
            .ok_or("a distant region is not a border")?;
        assert!(matches!(error, sl_fake_grid::Error::NotAdjacent { .. }));
        assert!(
            !running.agent.is_closed(),
            "the refusal costs the session nothing"
        );

        let hermit = RegionConfig {
            neighbours: sl_fake_grid::NeighbourPolicy::None,
            ..RegionConfig::default()
        };
        let alone = start_in(vec![hermit, adjacent_east_region()]).await?;
        assert!(
            alone._grid.neighbours_of("Fake Region").is_empty(),
            "a region that announces no neighbours has none to cross into"
        );
        Ok(())
    }

    /// **A crossing the client never completes leaves everything where it
    /// was.**
    ///
    /// The teleport path has had its arrival timeout asserted twice; the
    /// crossing path has the same branch —
    /// [`CROSSING_ARRIVAL_TIMEOUT`](sl_fake_grid::CROSSING_ARRIVAL_TIMEOUT),
    /// its own `wait_for_arrival` — and nothing had ever reached it. The
    /// destination here is a *neighbour*, which is what a crossing destination
    /// almost always is: the child circuit was opened by the neighbour
    /// announcement, not by this crossing, so the failure is not entitled to
    /// take it down. The client is stopped so its movement can never complete,
    /// which is the one way to hold a handover open deterministically.
    #[tokio::test]
    async fn a_crossing_that_never_arrives_leaves_the_neighbour_alone() -> Result<(), TestError> {
        let mut running = start_configured(
            vec![RegionConfig::default(), adjacent_east_region()],
            Some(SHORT_HANDOVER),
            ImitatedGrid::default(),
        )
        .await?;
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;
        let before = running._grid.sessions_in("Fake Region East").await;
        let before_seq = before.first().ok_or("no child")?.session_seq().await;

        // Stop the client: from here nothing can complete the movement.
        running.run.abort();
        let error = running
            ._grid
            .cross_agent(
                &running.agent,
                "Fake Region East",
                RegionCoordinates::new(2.0, 128.0, 26.0),
                Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await
            .err()
            .ok_or("a crossing nobody completes cannot succeed")?;
        assert!(matches!(error, sl_fake_grid::Error::CrossingTimedOut));

        let after = running._grid.sessions_in("Fake Region East").await;
        assert_eq!(after.len(), 1, "the neighbour's circuit is still there");
        let survivor = after.first().ok_or("no child")?;
        assert_eq!(
            survivor.session_seq().await,
            before_seq,
            "and it is the same session, not a replacement"
        );
        assert!(!survivor.is_closed());
        assert!(
            !running.agent.is_closed() && running.agent.with_sim(|sim| sim.is_root_agent()).await,
            "the agent stays the root agent of the region it never left"
        );
        Ok(())
    }

    /// How long the failure tests let the grid wait for an arrival that is
    /// never coming.
    ///
    /// Long enough that it is a *timeout* and not a race with the announcement
    /// that precedes it, short enough that every test of the failure half
    /// together costs less than a second. `TELEPORT_ARRIVAL_TIMEOUT` is thirty
    /// seconds and `CROSSING_ARRIVAL_TIMEOUT` fifteen, which is right for a
    /// viewer on a bad link and wrong for a suite.
    const SHORT_HANDOVER: Duration = Duration::from_millis(250);

    /// **A teleport into a region the agent already borders reuses its child
    /// circuit.**
    ///
    /// The third shape of a teleport destination, and the one with no test of
    /// its own: not the same region (answered in place) and not a stranger
    /// (opened on the spot), but a neighbour the client is *already* holding a
    /// circuit to. Opening a second session there would hand the client two
    /// simulators for one region handle and stream the destination's scene
    /// twice.
    #[tokio::test]
    async fn a_teleport_to_a_neighbour_reuses_its_child_session() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), adjacent_east_region()]).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        let mut teleports = running._grid.teleports();
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;

        // The session the *announcement* opened, before any teleport.
        let announced = running._grid.sessions_in("Fake Region East").await;
        assert_eq!(announced.len(), 1, "the neighbour was announced once");
        let announced_seq = announced.first().ok_or("no child")?.session_seq().await;

        let landing = RegionCoordinates::new(70.0, 200.0, 26.0);
        running
            .commands
            .send(Command::Teleport {
                region_handle: east,
                position: landing,
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            })
            .await?;
        let mut world_reset = None;
        running
            .wait_until("the arrival in the east region", |event| {
                if let Event::RegionChanged {
                    region_handle,
                    world_reset: reset,
                    ..
                } = event
                    && *region_handle == east
                {
                    world_reset = Some(*reset);
                }
                world_reset.is_some()
            })
            .await?;
        // The other half of the pair `inter_region_teleport_over_loopback`
        // pins: a destination the client already borders *and* already holds a
        // circuit to keeps its scene, where a distant unannounced one throws it
        // away. Both halves have to be nailed down, or "always reset" and
        // "never reset" each pass one test.
        assert_eq!(
            world_reset,
            Some(false),
            "a teleport next door re-bases the scene it has; it does not throw it away"
        );
        // …and the arrival says the same, which is what keeps the camera the
        // user aimed at the destination from being reset out from under them.
        let arrival = running
            .wait_for(|event| match event {
                Event::AgentArrived { arrival, .. } => Some(*arrival),
                _ => None,
            })
            .await?;
        assert_eq!(
            arrival,
            Arrival::NearTeleport,
            "a teleport that kept the world arrives as the near reach"
        );

        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        assert_eq!(
            notice.to_seq, announced_seq,
            "the teleport landed in the session the neighbour announcement opened, not a new one"
        );
        let after = running._grid.sessions_in("Fake Region East").await;
        assert_eq!(
            after.len(),
            1,
            "one session in the destination region, not two"
        );
        let destination = after.first().ok_or("no destination session")?;
        assert!(destination.with_sim(|sim| sim.is_root_agent()).await);
        // Where the request asked, not where the child was built — and come
        // down onto the ground from the few centimetres above it the request
        // named, as the region's avatar controller drops an avatar.
        let arrived = destination
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        assert_eq!(
            (arrived.x(), arrived.y()),
            (landing.x(), landing.y()),
            "the arrival is where the request asked, not where the child was built"
        );
        assert!(arrived.z() <= landing.z(), "{arrived:?}");
        Ok(())
    }

    /// The teleport screen's phases must reach the client **in order**, and the
    /// neighbour teleport is where that is hardest: the destination session is
    /// already open, so the grid has almost no work to do between the UDP
    /// `TeleportStart` and the CAPS `TeleportFinish` — and those two travel on
    /// different transports, which the client's driver reads with an unbiased
    /// select. Send the finish too soon and the client can decode it first,
    /// surfacing `TeleportFinished` ahead of `TeleportStarted` (see
    /// `sl-proto`'s `a_caps_finish_ahead_of_the_udp_start_reorders_the_phases`
    /// for exactly what that produces).
    ///
    /// The grid closes that window by waiting for the client's acknowledgement
    /// of the start before it sends the finish, so the whole sequence is
    /// collected here in **one** wait and asserted as an order, not a set.
    #[tokio::test]
    async fn a_neighbour_teleport_starts_before_it_finishes() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), adjacent_east_region()]).await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;

        running
            .commands
            .send(Command::Teleport {
                region_handle: east,
                position: RegionCoordinates::new(128.0, 128.0, 26.0),
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            })
            .await?;

        let mut phases: Vec<&'static str> = Vec::new();
        running
            .wait_until("the arrival in the east region", |event| match event {
                Event::TeleportStarted { .. } => {
                    phases.push("started");
                    false
                }
                Event::TeleportFinished { .. } => {
                    phases.push("finished");
                    false
                }
                Event::RegionChanged { region_handle, .. } if *region_handle == east => {
                    phases.push("region-changed");
                    true
                }
                _ => false,
            })
            .await?;

        assert_eq!(
            phases,
            vec!["started", "finished", "region-changed"],
            "the teleport screen goes up before the handover is announced"
        );
        Ok(())
    }

    /// A same-region request opens no second session at all — the shape of the
    /// matrix that has nothing to hand over, and so nothing to time out.
    #[tokio::test]
    async fn a_local_teleport_opens_no_second_session() -> Result<(), TestError> {
        let mut running = start().await?;
        let handle = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no region")?;
        running
            .commands
            .send(Command::Teleport {
                region_handle: handle,
                position: RegionCoordinates::new(10.0, 20.0, 30.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        running
            .wait_until("the local teleport", |event| {
                matches!(event, Event::TeleportLocal { .. })
            })
            .await?;
        assert_eq!(
            running._grid.sessions_in("Fake Region").await.len(),
            1,
            "a local hop stays in the session it started in"
        );
        Ok(())
    }

    /// **A teleport the client never completes takes its own destination back
    /// down.**
    ///
    /// The failure half of the distant shape. The client is stopped so its
    /// movement can never complete, which is the one way to hold a handover
    /// open deterministically; what is asserted is the grid-side cleanup, since
    /// a stopped client cannot report what it was told. That the refusal
    /// *reaches* a live client is
    /// [`teleport_to_unknown_region_is_refused`]'s claim.
    #[tokio::test]
    async fn a_teleport_that_never_arrives_abandons_a_fresh_destination() -> Result<(), TestError> {
        let running = start_configured(
            vec![RegionConfig::default(), east_region()],
            Some(SHORT_HANDOVER),
            ImitatedGrid::default(),
        )
        .await?;
        assert!(
            running
                ._grid
                .sessions_in("Fake Region East")
                .await
                .is_empty(),
            "ten regions east is no neighbour, so nothing is open there yet"
        );

        // Stop the client: from here nothing can answer the destination.
        running.run.abort();
        let error = running
            ._grid
            .teleport_agent(
                &running.agent,
                "Fake Region East",
                RegionCoordinates::new(64.0, 32.0, 25.0),
                Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await
            .err()
            .ok_or("a teleport nobody completes cannot succeed")?;
        assert!(matches!(error, sl_fake_grid::Error::TeleportTimedOut));
        assert!(
            running
                ._grid
                .sessions_in("Fake Region East")
                .await
                .is_empty(),
            "the session this teleport opened is abandoned with it"
        );
        assert!(
            !running.agent.is_closed() && running.agent.with_sim(|sim| sim.is_root_agent()).await,
            "the agent stays the root agent of the region it never left"
        );
        Ok(())
    }

    /// **A failed teleport leaves a *neighbour's* circuit alone.**
    ///
    /// The same failure, one destination shape over, and the opposite cleanup:
    /// the session was not this teleport's to abandon. It is still a
    /// neighbour, the client still holds its circuit, and tearing it down would
    /// punish it for a handover that failed elsewhere.
    #[tokio::test]
    async fn a_teleport_that_never_arrives_leaves_a_neighbour_child_alone() -> Result<(), TestError>
    {
        let mut running = start_configured(
            vec![RegionConfig::default(), adjacent_east_region()],
            Some(SHORT_HANDOVER),
            ImitatedGrid::default(),
        )
        .await?;
        running
            .wait_until("the east region's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East")
                }
                _ => false,
            })
            .await?;
        let before = running._grid.sessions_in("Fake Region East").await;
        let before_seq = before.first().ok_or("no child")?.session_seq().await;

        running.run.abort();
        let error = running
            ._grid
            .teleport_agent(
                &running.agent,
                "Fake Region East",
                RegionCoordinates::new(64.0, 32.0, 25.0),
                Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await
            .err()
            .ok_or("a teleport nobody completes cannot succeed")?;
        assert!(matches!(error, sl_fake_grid::Error::TeleportTimedOut));

        let after = running._grid.sessions_in("Fake Region East").await;
        assert_eq!(after.len(), 1, "the neighbour's circuit is still there");
        let survivor = after.first().ok_or("no child")?;
        assert_eq!(
            survivor.session_seq().await,
            before_seq,
            "and it is the same session, not a replacement"
        );
        assert!(!survivor.is_closed());
        assert!(
            !running.agent.is_closed() && running.agent.with_sim(|sim| sim.is_root_agent()).await,
            "the agent stays the root agent of the region it never left"
        );
        Ok(())
    }

    /// **A teleport retires the children of the region it left, and the
    /// destination announces its own.**
    ///
    /// A crossing has always done the first half. A teleport used to do
    /// neither, so an agent that hopped across the grid left one open circuit
    /// per region it had ever bordered, each still streaming to a client that
    /// is now nowhere near it.
    #[tokio::test]
    async fn a_teleport_retires_the_children_of_the_region_left_behind() -> Result<(), TestError> {
        let mut running = start_in(vec![
            RegionConfig::default(),
            next_door_region(),
            east_region(),
        ])
        .await?;
        let far = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no far region")?;
        let mut teleports = running._grid.teleports();
        running
            .wait_until("the neighbour's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region Next Door")
                }
                _ => false,
            })
            .await?;
        assert_eq!(
            running
                ._grid
                .sessions_in("Fake Region Next Door")
                .await
                .len(),
            1,
            "the neighbour is open before the teleport"
        );

        running
            .commands
            .send(Command::Teleport {
                region_handle: far,
                position: RegionCoordinates::new(64.0, 32.0, 25.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        assert_eq!(notice.region_name, "Fake Region East");

        assert!(
            running
                ._grid
                .sessions_in("Fake Region Next Door")
                .await
                .is_empty(),
            "the region the agent left bordered this one; the destination does not"
        );
        assert!(
            running._grid.sessions_in("Fake Region").await.is_empty(),
            "and the source itself was retired"
        );
        Ok(())
    }

    /// A request naming a region the grid does not serve is refused the way
    /// Second Life refuses it — `no_host`, over the event queue, the key
    /// repeated in an alert — and the client returns to its region intact.
    #[tokio::test]
    async fn teleport_to_unknown_region_is_refused() -> Result<(), TestError> {
        let mut running = start().await?;
        running
            .commands
            .send(Command::Teleport {
                region_handle: sl_client_tokio::RegionHandle::from_grid(2000, 2000),
                position: RegionCoordinates::new(128.0, 128.0, 25.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        let (reason, alert) = running
            .wait_for(|event| match event {
                Event::TeleportFailed { reason, alert_info } => {
                    Some((reason.clone(), alert_info.clone()))
                }
                _ => None,
            })
            .await?;
        assert_eq!(reason, "no_host");
        assert_eq!(
            alert.map(|alert| (alert.message, alert.extra_params)),
            Some(("no_host".to_owned(), String::new()))
        );
        // Still in the source region: a chat line from it arrives.
        running
            .agent
            .with_sim(|sim| {
                sim.send_chat_from_simulator(
                    "Home",
                    sl_proto::ChatSource::System,
                    sl_proto::Uuid::nil(),
                    ChatType::Normal,
                    1,
                    sl_proto::Camera::region_center().center,
                    "still here",
                    running.agent.now(),
                )
            })
            .await?;
        running
            .wait_for(|event| match event {
                Event::ChatReceived(message) if message.message == "still here" => Some(()),
                _ => None,
            })
            .await?;
        assert!(!running.agent.is_closed());
        Ok(())
    }

    /// A logout does not merely close the session machine: the grid forgets
    /// the session, so the socket, the scenario clone and the terrain it held
    /// are freed instead of leaking for the life of the process.
    #[tokio::test]
    async fn a_logged_out_session_is_pruned() -> Result<(), TestError> {
        let running = start().await?;
        let seq = running.agent.session_seq().await;
        assert!(
            running._grid.agent_by_seq(seq).await.is_some(),
            "the live session is in the grid's table"
        );

        running.commands.send(Command::Logout).await?;
        tokio::time::timeout(WAIT, async {
            while running._grid.agent_by_seq(seq).await.is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        assert!(
            running.agent.is_closed(),
            "the session machine closed on the logout"
        );
        Ok(())
    }

    /// **A logout closes the agent's child agents too.** A viewer sends its
    /// `LogoutRequest` to the root region only; the grid retires the child
    /// agents it opened in the neighbours (OpenSim's `CloseChildAgents` on
    /// logout). Without it a neighbour's session outlives the login and the
    /// grid still thinks the avatar is watching from next door.
    #[tokio::test]
    async fn a_logout_retires_the_neighbours_child_sessions() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), next_door_region()]).await?;
        running
            .wait_until("the neighbour's child circuit", |event| match event {
                Event::GenericMessage(generic) => {
                    sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region Next Door")
                }
                _ => false,
            })
            .await?;
        assert_eq!(
            running
                ._grid
                .sessions_in("Fake Region Next Door")
                .await
                .len(),
            1,
            "the neighbour is open before the logout"
        );

        running.commands.send(Command::Logout).await?;
        tokio::time::timeout(WAIT, async {
            while !running
                ._grid
                .sessions_in("Fake Region Next Door")
                .await
                .is_empty()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .map_err(|_elapsed| "the neighbour's child session outlived the logout")?;
        assert!(
            running._grid.sessions_in("Fake Region").await.is_empty(),
            "and the root session is gone"
        );
        Ok(())
    }

    /// A request for the agent's own region finishes as a `TeleportLocal`
    /// at the requested position — no new session. The grid is OpenSim's
    /// flavour, which states the look-at it was asked for; Second Life's states
    /// one of its own (`a_second_life_local_teleport_is_flagged_within_the_region`).
    #[tokio::test]
    async fn same_region_teleport_is_local() -> Result<(), TestError> {
        let mut running =
            start_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        let handle = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no region")?;
        running
            .commands
            .send(Command::Teleport {
                region_handle: handle,
                position: RegionCoordinates::new(10.0, 20.0, 30.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        let (position, look_at) = running
            .wait_for(|event| match event {
                Event::TeleportLocal {
                    position, look_at, ..
                } => Some((*position, look_at.clone())),
                _ => None,
            })
            .await?;
        assert_eq!(position, RegionCoordinates::new(10.0, 20.0, 30.0));
        // The arrival facing rides out with the landing position: a viewer applies
        // it at once rather than waiting for the simulator to echo it back as an
        // object update (viewer-arrival-orientation-snap).
        assert_eq!(
            (look_at.x, look_at.y, look_at.z),
            (1.0, 0.0, 0.0),
            "the requested look-at reaches the client's TeleportLocal event"
        );
        assert!(!running.agent.is_closed());
        Ok(())
    }

    /// A teleport asking for a place under the ground — a map teleport asks
    /// for height 0 — lands on it, as a simulator lands it: the avatar's
    /// centre half its height above the terrain, where the request's x and y
    /// are kept.
    #[tokio::test]
    async fn a_teleport_below_the_ground_lands_on_it() -> Result<(), TestError> {
        let mut running = start().await?;
        let handle = running
            ._grid
            .region_handle("Fake Region")
            .ok_or("no region")?;
        running
            .commands
            .send(Command::Teleport {
                region_handle: handle,
                position: RegionCoordinates::new(10.0, 20.0, 0.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        let position = running
            .wait_for(|event| match event {
                Event::TeleportLocal { position, .. } => Some(*position),
                _ => None,
            })
            .await?;
        let ground = f32::from(sl_fake_grid::scenario::STOCK_TERRAIN_HEIGHT_M);
        assert_eq!(
            position,
            RegionCoordinates::new(
                10.0,
                20.0,
                ground + sl_fake_grid::AVATAR_CENTRE_ABOVE_GROUND_M
            )
        );
        Ok(())
    }

    /// The grid-initiated helper (what a lure or a scripted push does) moves
    /// the client without any request of its own and hands back the
    /// destination session.
    #[tokio::test]
    async fn grid_initiated_teleport_lands_the_client() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), east_region()]).await?;
        let source = running.agent.clone();
        let grid = &running._grid;
        let teleport = grid.teleport_agent(
            &source,
            "Fake Region East",
            RegionCoordinates::new(100.0, 100.0, 21.0),
            Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        );
        // The helper resolves only once the client arrived, so the client's
        // events are drained concurrently.
        let (dest, landed) = tokio::join!(
            teleport,
            wait_on(&mut running.events, |event| match event {
                Event::RegionChanged { region_handle, .. } => Some(*region_handle),
                _ => None,
            })
        );
        let dest = dest?;
        let landed = landed?;
        assert_eq!(
            Some(landed),
            running._grid.region_handle("Fake Region East")
        );
        assert!(source.is_closed());
        assert!(dest.with_sim(|sim| sim.is_root_agent()).await);
        assert_ne!(dest.session_seq().await, source.session_seq().await);
        Ok(())
    }

    /// An unknown region name is refused by the helper before anything goes
    /// on the wire.
    #[tokio::test]
    async fn grid_initiated_teleport_to_unknown_region_errors() -> Result<(), TestError> {
        let running = start().await?;
        let result = running
            ._grid
            .teleport_agent(
                &running.agent,
                "Nowhere",
                RegionCoordinates::new(1.0, 1.0, 1.0),
                Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await;
        assert!(matches!(
            result,
            Err(sl_fake_grid::Error::UnknownRegion { .. })
        ));
        Ok(())
    }

    /// A landmark teleport: the landmark asset (a `Landmark version 2` body
    /// naming the east region's fixed id) is served from the scenario's asset
    /// store, resolved to the region, and the client lands at the landmark's
    /// position with the `sending_landmark` progress key.
    #[tokio::test]
    async fn landmark_teleport_resolves_the_region_id() -> Result<(), TestError> {
        let east_id = sl_proto::Uuid::from_u128(0xea57);
        let landmark_key = sl_client_tokio::AssetKey::from(sl_proto::Uuid::from_u128(0x1a5d));
        let mut scenario = sl_fake_grid::Scenario::default();
        scenario.assets.insert(
            landmark_key,
            sl_proto::landmark_to_wire(east_id, RegionCoordinates::new(12.0, 34.0, 56.0)),
        );
        let east = RegionConfig {
            region_id: Some(east_id),
            ..east_region()
        };
        let mut running = start_in(vec![
            RegionConfig {
                scenario: Some(scenario),
                ..RegionConfig::default()
            },
            east,
        ])
        .await?;
        let mut teleports = running._grid.teleports();
        running
            .commands
            .send(Command::TeleportViaLandmark {
                landmark: Some(landmark_key),
            })
            .await?;
        let mut progress = Vec::new();
        let landed = running
            .wait_for(|event| match event {
                Event::TeleportProgress { message, .. } => {
                    progress.push(message.clone());
                    None
                }
                Event::RegionChanged { region_handle, .. } => Some(*region_handle),
                _ => None,
            })
            .await?;
        assert_eq!(
            Some(landed),
            running._grid.region_handle("Fake Region East")
        );
        assert!(
            progress.contains(&"sending_landmark".to_owned()),
            "{progress:?}"
        );
        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        let dest = running
            ._grid
            .agent_by_seq(notice.to_seq)
            .await
            .ok_or("destination session missing")?;
        // There, or already falling from it: the region's avatar controller
        // drops an avatar that arrives in the air.
        let arrived = dest.with_sim(|sim| sim.arrival_position().position).await;
        assert_eq!((arrived.x(), arrived.y()), (12.0, 34.0));
        assert!(arrived.z() <= 56.0, "{arrived:?}");
        Ok(())
    }

    /// A landmark the asset store does not hold is refused with
    /// `nolandmark_tport`.
    #[tokio::test]
    async fn unknown_landmark_is_refused() -> Result<(), TestError> {
        let mut running = start().await?;
        running
            .commands
            .send(Command::TeleportViaLandmark {
                landmark: Some(sl_client_tokio::AssetKey::from(sl_proto::Uuid::from_u128(
                    0xbad,
                ))),
            })
            .await?;
        let reason = running
            .wait_for(|event| match event {
                Event::TeleportFailed { reason, .. } => Some(reason.clone()),
                _ => None,
            })
            .await?;
        assert_eq!(reason, "nolandmark_tport");
        Ok(())
    }

    /// "Teleport home" (a landmark request with no landmark) lands the agent
    /// in its start region — from the east region that is a real move back.
    #[tokio::test]
    async fn teleport_home_returns_to_the_start_region() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), east_region()]).await?;
        let mut teleports = running._grid.teleports();
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        running
            .commands
            .send(Command::Teleport {
                region_handle: east,
                position: RegionCoordinates::new(1.0, 2.0, 3.0),
                look_at: Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        running
            .wait_for(|event| match event {
                Event::RegionChanged { region_handle, .. } if *region_handle == east => Some(()),
                _ => None,
            })
            .await?;
        let _first = tokio::time::timeout(WAIT, teleports.recv()).await??;

        running
            .commands
            .send(Command::TeleportViaLandmark { landmark: None })
            .await?;
        let mut progress = Vec::new();
        let landed = running
            .wait_for(|event| match event {
                Event::TeleportProgress { message, .. } => {
                    progress.push(message.clone());
                    None
                }
                Event::RegionChanged { region_handle, .. } => Some(*region_handle),
                _ => None,
            })
            .await?;
        assert_eq!(Some(landed), running._grid.region_handle("Fake Region"));
        assert!(
            progress.contains(&"sending_home".to_owned()),
            "{progress:?}"
        );
        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        assert_eq!(notice.region_name, "Fake Region");
        Ok(())
    }

    /// The `VIA_LURE` flag every accepted lure carries.
    const VIA_LURE: u32 = sl_client_tokio::TeleportFlags::VIA_LURE;

    /// A lure id naming `position` in the region `handle`, packed the OpenSim
    /// way. The fake grid reads it on either flavour, so that a test can name
    /// a destination without an avatar to offer it; the lures it holds are
    /// only those of the offers it passed on.
    fn lure_to(handle: sl_client_tokio::RegionHandle, x: u16, y: u16, z: u16) -> Command {
        let place = sl_proto::FakeParcelId {
            region_handle: handle,
            x,
            y,
            z,
        };
        Command::AcceptTeleportLure {
            lure_id: sl_client_tokio::LureId::from(place.to_uuid()),
        }
    }

    /// A lure id no grid issued, and which does not read as a place either.
    fn unheld_lure() -> Command {
        Command::AcceptTeleportLure {
            lure_id: sl_client_tokio::LureId::from(sl_proto::Uuid::from_u128(
                0x3b6b_7c62_8f8f_4e34_9c1a_79c2_e2ba_0fd1,
            )),
        }
    }

    /// Second Life's accepted lures, as measured on aditi (2026-10-07): the
    /// line `completing` comes first, ahead of the two every teleport to a
    /// location has; a lure within the region carries it too, flagged
    /// `WITHIN_REGION`; the finish says `VIA_LURE`; and a lure the grid does
    /// not hold is answered with nothing at all.
    #[tokio::test]
    async fn a_second_life_lure_opens_with_completing_and_an_unheld_one_is_not_answered()
    -> Result<(), TestError> {
        let mut running = start_configured(
            vec![RegionConfig::default(), east_region()],
            None,
            ImitatedGrid::SecondLife,
        )
        .await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;

        running.commands.send(lure_to(east, 40, 50, 60)).await?;
        let mut starts = Vec::new();
        let mut lines = Vec::new();
        let finished = running
            .wait_for(|event| match event {
                Event::TeleportStarted { flags } => {
                    starts.push(flags.0);
                    None
                }
                Event::TeleportProgress {
                    message,
                    teleport_flags,
                } => {
                    lines.push((message.clone(), *teleport_flags));
                    None
                }
                Event::TeleportFinished { flags, .. } => Some(flags.0),
                _ => None,
            })
            .await?;
        assert_eq!(starts, [VIA_LURE]);
        assert_eq!(
            lines,
            [
                ("completing".to_owned(), VIA_LURE),
                ("resolving".to_owned(), VIA_LURE),
                ("Sending to destination.".to_owned(), VIA_LURE),
            ]
        );
        assert_eq!(finished, VIA_LURE);
        running
            .wait_for(|event| match event {
                Event::RegionChanged { region_handle, .. } if *region_handle == east => Some(()),
                _ => None,
            })
            .await?;

        // A lure to somewhere in the region the agent already stands in.
        running.commands.send(lure_to(east, 70, 80, 60)).await?;
        let local = teleport_trace(&mut running).await?;
        let within = VIA_LURE | sl_client_tokio::TeleportFlags::WITHIN_REGION;
        assert_eq!(local.starts, [within]);
        assert_eq!(local.progress, ["completing"]);
        assert_eq!(local.local, Some(within));

        // A lure the grid does not hold: silence. (Last, because the client is
        // left waiting out its own deadline.)
        running.commands.send(unheld_lure()).await?;
        let answered = tokio::time::timeout(
            Duration::from_secs(2),
            running.wait_for(|event| {
                matches!(
                    event,
                    Event::TeleportStarted { .. }
                        | Event::TeleportProgress { .. }
                        | Event::TeleportFailed { .. }
                )
                .then_some(())
            }),
        )
        .await;
        assert!(
            answered.is_err(),
            "a Second-Life-flavoured grid answered a lure it does not hold"
        );
        Ok(())
    }

    /// OpenSim's accepted lures, as measured on the local grid (2026-10-07):
    /// no line; a `TeleportFinish` that says `VIA_LOCATION`, as OpenSim's says
    /// of every teleport; and a lure it cannot read as a place refused as a
    /// region that does not exist, instead of starting.
    #[tokio::test]
    async fn an_open_sim_lure_finishes_via_location_and_an_unreadable_one_names_no_region()
    -> Result<(), TestError> {
        let mut running = start_configured(
            vec![RegionConfig::default(), east_region()],
            None,
            ImitatedGrid::OpenSim,
        )
        .await?;
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;

        running.commands.send(unheld_lure()).await?;
        let refused = teleport_trace(&mut running).await?;
        assert_eq!(refused.starts, Vec::<u32>::new());
        assert_eq!(
            refused.failed,
            Some((
                "The region you tried to teleport to was not found".to_owned(),
                None
            ))
        );

        running.commands.send(lure_to(east, 40, 50, 60)).await?;
        let mut starts = Vec::new();
        let mut lines = Vec::new();
        let finished = running
            .wait_for(|event| match event {
                Event::TeleportStarted { flags } => {
                    starts.push(flags.0);
                    None
                }
                Event::TeleportProgress { message, .. } => {
                    lines.push(message.clone());
                    None
                }
                Event::TeleportFinished { flags, .. } => Some(flags.0),
                _ => None,
            })
            .await?;
        assert_eq!(starts, [VIA_LURE]);
        assert_eq!(lines, Vec::<String>::new());
        assert_eq!(finished, VIA_LOCATION);

        // A lure within the region: the request's flag and nothing more.
        running
            .wait_for(|event| match event {
                Event::RegionChanged { region_handle, .. } if *region_handle == east => Some(()),
                _ => None,
            })
            .await?;
        running.commands.send(lure_to(east, 70, 80, 60)).await?;
        let local = teleport_trace(&mut running).await?;
        assert_eq!(local.starts, [VIA_LURE]);
        assert_eq!(local.progress, Vec::<String>::new());
        assert_eq!(local.local, Some(VIA_LURE));
        Ok(())
    }

    /// A lure into a region rated above the agent's maturity preference:
    /// Second Life refuses it as it refuses a location teleport there, but
    /// with the failure alone — no start and no line — and OpenSim lets the
    /// agent in.
    #[tokio::test]
    async fn a_lure_above_the_maturity_preference_is_refused_without_a_start()
    -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut running = start_configured(
                vec![
                    RegionConfig::default(),
                    RegionConfig {
                        maturity: sl_proto::Maturity::Mature,
                        ..east_region()
                    },
                ],
                None,
                imitates,
            )
            .await?;
            let east = running
                ._grid
                .region_handle("Fake Region East")
                .ok_or("no east region")?;
            running
                .commands
                .send(Command::SetAgentPreferences(Box::new(
                    sl_client_tokio::AgentPreferences {
                        max_access_pref: Some("PG".to_owned()),
                        ..sl_client_tokio::AgentPreferences::default()
                    },
                )))
                .await?;
            running
                .wait_for(|event| {
                    matches!(event, Event::AgentPreferences(preferences)
                        if preferences.max_access_pref.as_deref() == Some("PG"))
                    .then_some(())
                })
                .await?;
            running.commands.send(lure_to(east, 40, 50, 60)).await?;
            let trace = teleport_trace(&mut running).await?;
            match imitates {
                ImitatedGrid::SecondLife => {
                    assert_eq!(trace.starts, Vec::<u32>::new());
                    assert_eq!(trace.progress, Vec::<String>::new());
                    let (reason, alert) = trace.failed.ok_or("the lure was not refused")?;
                    assert!(reason.contains("maturity Rating"), "{reason}");
                    assert_eq!(
                        alert.map(|alert| alert.message).as_deref(),
                        Some("RegionTPAccessBlocked")
                    );
                }
                ImitatedGrid::OpenSim => assert!(trace.moved, "{trace:?}"),
            }
        }
        Ok(())
    }

    /// Accepting a lure whose id packs the destination the OpenSim way (a
    /// fake parcel id: handle + position) lands the agent there, with the
    /// lure flag echoed.
    #[tokio::test]
    async fn lure_acceptance_decodes_the_fake_parcel_id() -> Result<(), TestError> {
        let mut running = start_in(vec![RegionConfig::default(), east_region()]).await?;
        let mut teleports = running._grid.teleports();
        let east = running
            ._grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;

        running.commands.send(lure_to(east, 40, 50, 60)).await?;
        let (landed, flags) = running
            .wait_for(|event| match event {
                Event::TeleportFinished {
                    region_handle,
                    flags,
                    ..
                } => Some((*region_handle, *flags)),
                _ => None,
            })
            .await?;
        assert_eq!(landed, east);
        assert_ne!(flags.0 & sl_proto::TeleportFlags::VIA_LURE, 0);
        running
            .wait_for(|event| match event {
                Event::RegionChanged { region_handle, .. } if *region_handle == east => Some(()),
                _ => None,
            })
            .await?;
        let notice = tokio::time::timeout(WAIT, teleports.recv()).await??;
        let dest = running
            ._grid
            .agent_by_seq(notice.to_seq)
            .await
            .ok_or("destination session missing")?;
        // There, or already falling from it: the region's avatar controller
        // drops an avatar that arrives in the air.
        let arrived = dest.with_sim(|sim| sim.arrival_position().position).await;
        assert_eq!((arrived.x(), arrived.y()), (40.0, 50.0));
        assert!(arrived.z() <= 60.0, "{arrived:?}");
        Ok(())
    }

    /// Every builder method of `PrimFixture` survives the round trip through
    /// the real wire: the catalogue's prims are seeded on the grid, the real
    /// client decodes the `ObjectUpdate`s they travel in, and the typed
    /// `extra` / particle / texture-animation views plus the raw
    /// `texture_entry` blob it comes back with are exactly what the fixture
    /// encoded.
    ///
    /// The comparison is against the fixture's own **blob**, not its typed
    /// view: the wire is the contract, and some blocks (the flexi floats) are
    /// quantized on the way out, so what a viewer can possibly see is what
    /// decoding the blob gives.
    #[tokio::test]
    async fn the_catalogue_reaches_the_client_field_for_field() -> Result<(), TestError> {
        let fixture = sl_fake_grid::catalogue();
        let seeded: Vec<sl_proto::Object> = fixture.world.objects.iter().cloned().collect();
        assert!(
            seeded.len() >= sl_fake_grid::fixtures::catalogue::NAMES.len(),
            "the catalogue seeded only {} objects",
            seeded.len()
        );
        let region = fixture.into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;

        // Collect the client's view of every seeded prim; the arrival burst
        // sends them all in one `ObjectUpdate`, but the client surfaces them
        // one event each and may re-send.
        let wanted: std::collections::HashSet<sl_proto::RegionLocalObjectId> =
            seeded.iter().map(|object| object.local_id).collect();
        let mut seen: std::collections::HashMap<sl_proto::RegionLocalObjectId, sl_proto::Object> =
            std::collections::HashMap::new();
        while seen.len() < wanted.len() {
            running
                .wait_for(|event| {
                    if let Event::ObjectAdded(object) | Event::ObjectUpdated(object) = event
                        && wanted.contains(&object.local_id)
                    {
                        let _previous = seen.insert(object.local_id, (**object).clone());
                    }
                    Some(())
                })
                .await?;
        }

        for fixture_object in &seeded {
            let name = sl_fake_grid::fixtures::catalogue::entries()
                .into_iter()
                .find(|entry| entry.local_id == fixture_object.local_id)
                .map_or_else(|| "linkset-child".to_owned(), |entry| entry.name.to_owned());
            let received = seen
                .get(&fixture_object.local_id)
                .ok_or_else(|| format!("{name} never reached the client"))?;

            assert_eq!(
                received.full_id, fixture_object.full_id,
                "{name} arrived with a different full id"
            );
            assert_eq!(
                received.texture_entry, fixture_object.texture_entry,
                "{name}'s texture entry changed on the wire"
            );
            assert_eq!(
                received.extra,
                sl_proto::decode_extra_params(&fixture_object.extra_params),
                "{name}'s extra params changed on the wire"
            );
            assert_eq!(
                received.particles,
                sl_proto::decode_particle_system(&fixture_object.particle_system),
                "{name}'s particle system changed on the wire"
            );
            assert_eq!(
                received.texture_animation,
                sl_proto::decode_texture_anim(&fixture_object.texture_anim),
                "{name}'s texture animation changed on the wire"
            );
            assert_eq!(
                received.parent_id, fixture_object.parent_id,
                "{name} arrived under a different parent"
            );
            assert_eq!(
                received.text, fixture_object.text,
                "{name}'s hover text changed on the wire"
            );
            assert_eq!(
                received.motion.position, fixture_object.motion.position,
                "{name} arrived somewhere else"
            );
        }
        Ok(())
    }

    /// The catalogue's NPC arrives as another avatar: its body, then the
    /// appearance naming its bakes, then the animations it plays, then the
    /// attachment parented to it — and the bakes the appearance names are
    /// fetchable over `GetTexture`, the way a viewer gets them on OpenSim.
    #[tokio::test]
    async fn the_catalogue_npc_arrives_with_appearance_and_attachment() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{
            NPC_AGENT, NPC_ANIMATION, NPC_ATTACHMENT_LOCAL_ID, NPC_ATTACHMENT_POINT, NPC_LOCAL_ID,
            npc,
        };

        let npc = npc();
        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;

        // 1. The body: an avatar-pcode object under the NPC's own id, wearing
        //    the name-values the viewer labels it with.
        let body = running
            .wait_for(|event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                    if object.local_id == NPC_LOCAL_ID =>
                {
                    Some((**object).clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(body.pcode, sl_proto::pcode::AVATAR);
        assert_eq!(body.full_id.uuid(), NPC_AGENT);
        assert!(
            body.name_values()
                .iter()
                .any(|pair| pair.name == "FirstName" && pair.value == "Catalogue"),
            "the NPC arrived unnamed: {:?}",
            body.name_value
        );

        // 2. The appearance: the bakes in their `avatar_texture` slots.
        let appearance = running
            .wait_for(|event| match event {
                Event::AvatarAppearance(appearance) if appearance.avatar_id.uuid() == NPC_AGENT => {
                    Some((**appearance).clone())
                }
                _ => None,
            })
            .await?;
        for bake in &npc.appearance.bakes {
            assert_eq!(
                appearance.texture_entry.texture_id(bake.slot),
                Some(bake.texture),
                "the bake for slot {} did not survive",
                bake.slot
            );
        }
        assert_eq!(
            appearance.visual_params.len(),
            npc.appearance.visual_params.len(),
            "the visual params were truncated on the wire"
        );

        // 3. The animations it is playing.
        let animations = running
            .wait_for(|event| match event {
                Event::AvatarAnimation {
                    avatar_id,
                    animations,
                    ..
                } if avatar_id.uuid() == NPC_AGENT => Some(animations.clone()),
                _ => None,
            })
            .await?;
        assert!(
            animations
                .iter()
                .any(|animation| animation.anim_id == NPC_ANIMATION),
            "the NPC is not playing its animation: {animations:?}"
        );

        // 4. The attachment: a child of the body, on the point it is worn at.
        let attachment = running
            .wait_for(|event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                    if object.local_id == NPC_ATTACHMENT_LOCAL_ID =>
                {
                    Some((**object).clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(attachment.parent_id, NPC_LOCAL_ID);
        assert_eq!(attachment.attachment_point_id(), Some(NPC_ATTACHMENT_POINT));
        assert!(
            appearance
                .attachments
                .iter()
                .any(|worn| worn.id == attachment.full_id),
            "the appearance does not list the attachment"
        );

        // 5. The bakes are served: the appearance names ids a viewer can
        //    actually fetch.
        let head = npc
            .appearance
            .bakes
            .first()
            .ok_or("the catalogue NPC has no bakes")?
            .texture;
        running
            .commands
            .send(Command::FetchTexture {
                texture_id: head,
                discard_level: sl_proto::j2c::DiscardLevel::FULL,
            })
            .await?;
        let bake = running
            .wait_for(|event| match event {
                Event::TextureReceived(fetched) if fetched.id == head => Some(fetched.data.clone()),
                _ => None,
            })
            .await?;
        assert!(!bake.is_empty(), "the NPC's head bake came back empty");
        Ok(())
    }

    /// Every built-in library texture a viewer falls back to on arrival — the
    /// sun and moon discs, the cloud noise, the two sky overlays, the star
    /// bloom, the wave normal and the blank plywood — is served under its real
    /// Linden id, and what comes back decodes.
    ///
    /// Without them a stock arrival is eight fetches that each burn six
    /// retries before giving up, drowning the arrival log; and the sky draws no
    /// sun at all. Decoding rather than only length-checking is the point: an
    /// unfetchable id and an id serving eight bytes of nothing fail the same
    /// way in a renderer.
    #[tokio::test]
    async fn every_built_in_library_texture_is_fetchable() -> Result<(), TestError> {
        let mut running = start().await?;
        let wanted: Vec<uuid::Uuid> = sl_proto::BUILTIN_ENVIRONMENT_TEXTURES
            .into_iter()
            .chain(core::iter::once(sl_proto::DEFAULT_PRIM_TEXTURE))
            .collect();
        for id in wanted {
            let texture_id = sl_client_tokio::TextureKey::from(id);
            running
                .commands
                .send(Command::FetchTexture {
                    texture_id,
                    discard_level: sl_proto::j2c::DiscardLevel::FULL,
                })
                .await?;
            let bytes = running
                .wait_for(|event| match event {
                    Event::TextureReceived(fetched) if fetched.id == texture_id => {
                        Some(fetched.data.clone())
                    }
                    _ => None,
                })
                .await?;
            let decoded = sl_texture::decode_j2c(&bytes, sl_proto::j2c::DiscardLevel::FULL)
                .map_err(|error| format!("the built-in texture {id} did not decode: {error}"))?;
            assert!(
                decoded.width > 0 && decoded.height > 0,
                "the built-in texture {id} decoded to nothing"
            );
        }
        Ok(())
    }

    /// The arriving agent is sent its **own** `AvatarAppearance`, and the
    /// bakes it names are fetchable.
    ///
    /// Without one, a viewer has no visual params and no texture entry for
    /// itself: it spawns the avatar, poses its skeleton, and draws no body at
    /// all — which is exactly what a fake-grid login looked like, a name tag
    /// hanging in mid-air over nothing.
    #[tokio::test]
    async fn the_arriving_agent_gets_its_own_appearance() -> Result<(), TestError> {
        let mut running = start().await?;
        let me = running.agent.agent_id();
        // The appearance and the animation are asked for in one wait: which
        // comes first is the grid's business. A Second-Life-flavoured grid
        // sends the appearance once the viewer's handshake reply has said it
        // understands one, which a viewer that completes its movement first
        // makes later than the arrival burst the animation is in.
        //
        // The agent is told what it is *playing* because a real simulator
        // always has an answer — OpenSim stands an arriving agent up before
        // it has moved — and an avatar the grid signals nothing for is one no
        // motion drives: the reference viewer draws it folded forwards in its
        // raw rest pose, which is what a fake-grid arrival looked like once
        // the body became visible at all.
        let mut appearance = None;
        let mut animations = None;
        running
            .wait_until(
                "the agent's own appearance and the animation it is playing",
                |event| {
                    match event {
                        Event::AvatarAppearance(own) if own.avatar_id == me => {
                            appearance = Some((**own).clone());
                        }
                        Event::AvatarAnimation {
                            avatar_id,
                            animations: playing,
                            ..
                        } if *avatar_id == me => animations = Some(playing.clone()),
                        _ => {}
                    }
                    appearance.is_some() && animations.is_some()
                },
            )
            .await?;
        let appearance = appearance.ok_or("no appearance of the agent itself")?;
        let animations = animations.ok_or("no animation of the agent itself")?;
        // The default flavour central-bakes, so the appearance carries the
        // parameters the grid baked the outfit with.
        let outfit = running
            .agent
            .baked_outfit()
            .await
            .ok_or("the grid baked no outfit")?;
        assert_eq!(
            appearance.visual_params.len(),
            outfit.visual_params.len(),
            "the own avatar's visual params were truncated on the wire"
        );
        assert!(
            animations.iter().any(|animation| {
                sl_anim::builtin_animation(animation.anim_id)
                    .is_some_and(|builtin| builtin.name == "stand")
            }),
            "the arriving agent is not standing: {animations:?}"
        );

        // Every baked slot the entry names is served, so the body is painted
        // rather than left with seven failed texture fetches. The default
        // flavour central-bakes, so the bakes come from the appearance service
        // the login named, by the route the reference fetches them by.
        let service = running
            .appearance_service
            .clone()
            .ok_or("a central-baking login named no appearance service")?;
        let http = reqwest::Client::new();
        let mut baked = 0_usize;
        for (slot, name) in [
            (sl_proto::avatar_texture::HEAD_BAKED, "head"),
            (sl_proto::avatar_texture::UPPER_BAKED, "upper"),
            (sl_proto::avatar_texture::LOWER_BAKED, "lower"),
        ] {
            let texture = appearance
                .texture_entry
                .texture_id(slot)
                .ok_or("a baked slot with no texture")?;
            assert_ne!(
                texture.uuid(),
                sl_proto::avatar_texture::IMG_DEFAULT_AVATAR,
                "slot {slot} is still the un-baked sentinel"
            );
            let url = service.join(&format!("texture/{}/{name}/{}", me.uuid(), texture.uuid()))?;
            let response = http.get(url).send().await?.error_for_status()?;
            let bytes = response.bytes().await?;
            assert!(!bytes.is_empty(), "slot {slot}'s bake came back empty");
            // A bake is a five-component (`R G B alpha mask`) codestream, and
            // for these three slots in particular that is not cosmetic: the
            // reference viewer asks its fetcher for the fifth plane as the
            // avatar's morph mask, and when the read fails it discards the
            // colour decode along with it and marks the texture missing — so a
            // three-component bake that fetches, decodes and looks perfect
            // still leaves the agent's own avatar a cloud forever.
            let header = sl_proto::j2c::parse_header_unvalidated(&bytes)
                .ok_or("slot {slot}'s bake is not a J2C codestream")?;
            assert_eq!(
                header.components, 5,
                "slot {slot}'s bake is not a five-component baked avatar texture"
            );
            baked += 1;
        }
        assert_eq!(baked, 3, "one bake per body region");
        Ok(())
    }

    /// **The catalogue's `sound-box` loops a clip the client can fetch.**
    ///
    /// A looping in-world sound is a *field of the object*, not a message:
    /// OpenSim's `SoundModule::LoopSound` writes it onto the prim and schedules
    /// a full update precisely so an avatar arriving later hears it too, and
    /// the reference viewer reads those fields back in
    /// `LLViewerObject::processUpdateMessage`. So this asserts the arrival
    /// burst — what an avatar walking in is told — carries the sound, its gain,
    /// its `LOOP` flag, its radius and the owner id a mute would name, and that
    /// the clip it names is really served.
    ///
    /// The `AttachedSound` **message** is the other half (a non-looping
    /// `llPlaySound`), and it is driven from the grid side here because
    /// nothing on arrival sends one.
    #[tokio::test]
    async fn the_catalogue_sound_box_loops_a_fetchable_clip() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{
            SOUND_CLIP, SOUND_GAIN, SOUND_RADIUS_METRES, entry,
        };

        let sound_box = entry("sound-box").ok_or("the catalogue has no sound-box")?;
        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;

        let object = running
            .wait_for(|event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                    if object.full_id == sound_box.full_id =>
                {
                    Some(object.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(
            object.sound, SOUND_CLIP,
            "the arrival burst does not carry the looping sound"
        );
        assert!(
            sl_proto::SoundFlags(object.sound_flags).is_loop(),
            "the sound is not marked looping"
        );
        assert!((object.gain - SOUND_GAIN).abs() < f32::EPSILON);
        assert!((object.sound_radius - SOUND_RADIUS_METRES).abs() < f32::EPSILON);
        assert!(
            !object.owner_id.is_nil(),
            "a sounding prim must name its owner: it is one of the two ids a \
             viewer mutes a noisy object by"
        );

        // The clip itself: the fixture tone, byte for byte.
        running
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(SOUND_CLIP),
                asset_type: sl_proto::AssetType::Sound,
                byte_range: None,
            })
            .await?;
        let clip = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == SOUND_CLIP => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(
            clip,
            sl_test_assets::sound::marker_tone(sl_test_assets::sound::tones::MID)?
        );

        // The message half: a non-looping `llPlaySound` on the same prim.
        let owner = sl_types::key::OwnerKey::Agent(sl_types::key::AgentKey::from(object.owner_id));
        running
            .agent
            .with_sim(|sim| {
                sim.send_attached_sound(
                    sound_box.full_id,
                    owner,
                    sl_proto::AssetKey::from(SOUND_CLIP),
                    0.5,
                    sl_proto::SoundFlags::default(),
                    sim_now(),
                )
            })
            .await?;
        let attached = running
            .wait_for(|event| match event {
                Event::AttachedSound {
                    sound_id,
                    object_id,
                    gain,
                    flags,
                    ..
                } if *object_id == sound_box.full_id => Some((*sound_id, *gain, *flags)),
                _ => None,
            })
            .await?;
        assert_eq!(attached.0, SOUND_CLIP);
        assert!((attached.1 - 0.5).abs() < f32::EPSILON);
        assert!(
            !attached.2.is_loop(),
            "an `llPlaySound` one-shot must not arrive marked as a loop"
        );
        Ok(())
    }

    /// The catalogue's assets are actually served: the checker texture comes
    /// back over `GetTexture` and the mesh over `GetMesh2`, so a prim naming
    /// one is not pointing at a 404.
    #[tokio::test]
    async fn the_catalogue_assets_are_fetchable() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{CHECKER_TEXTURE, MESH_ASSET};

        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;
        running
            .commands
            .send(Command::FetchTexture {
                texture_id: CHECKER_TEXTURE,
                discard_level: sl_proto::j2c::DiscardLevel::FULL,
            })
            .await?;
        let texture = running
            .wait_for(|event| match event {
                Event::TextureReceived(fetched) if fetched.id == CHECKER_TEXTURE => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert!(!texture.is_empty(), "the checker texture came back empty");

        running
            .commands
            .send(Command::FetchMesh {
                mesh_id: MESH_ASSET,
                byte_range: None,
            })
            .await?;
        let mesh = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == MESH_ASSET.uuid() => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        // What comes back is the mesh asset the fixture wrote: its header
        // parses and names every level of detail.
        assert_eq!(mesh, sl_test_assets::mesh::unit_cube_mesh_asset()?);
        Ok(())
    }

    /// **A capability fetch carrying a `Range` returns the range, not the
    /// asset.**
    ///
    /// This is how a viewer pulls one mesh level of detail out of a mesh asset
    /// without transferring the rest: the asset's header names each LOD's byte
    /// offsets and the fetcher asks for exactly that span. The asset caps have
    /// honoured a `Range` since they were written and no test had ever sent
    /// one — and a grid that ignored the header and answered `200` with the
    /// whole asset would look identical to a client that only inspects the
    /// bytes it asked about, so the assertion is that what comes back is
    /// *shorter* as well as equal.
    ///
    /// Both asset surfaces are asked, because they are two capabilities:
    /// `GetMesh2` (the mesh route) and `ViewerAsset` (the generic one).
    #[tokio::test]
    async fn a_ranged_capability_fetch_returns_only_the_range() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{MESH_ASSET, NPC_ANIMATION};

        /// The span asked for: not at the start of the asset, so an answer that
        /// ignored the header would differ in its bytes and not only its
        /// length, and not `0..len-1`, which a server may honestly answer whole.
        const RANGE: (u32, u32) = (16, 47);
        /// How many bytes an inclusive `RANGE` covers.
        const RANGE_LEN: usize = 32;

        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;

        let whole_mesh = sl_test_assets::mesh::unit_cube_mesh_asset()?;
        assert!(
            whole_mesh.len() > RANGE_LEN,
            "a range test needs an asset longer than the range"
        );
        running
            .commands
            .send(Command::FetchMesh {
                mesh_id: MESH_ASSET,
                byte_range: Some(RANGE),
            })
            .await?;
        let slice = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == MESH_ASSET.uuid() => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(slice.len(), RANGE_LEN, "a ranged fetch is the range's size");
        assert_eq!(
            slice,
            whole_mesh
                .get(16..48)
                .ok_or("the mesh asset is too short")?,
            "the bytes are the ones at the offsets asked for"
        );

        // The generic asset capability answers the same way.
        let whole_animation = sl_test_assets::anim::chest_twist_animation_asset();
        running
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(NPC_ANIMATION),
                asset_type: sl_proto::AssetType::Animation,
                byte_range: Some(RANGE),
            })
            .await?;
        let slice = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == NPC_ANIMATION => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(slice.len(), RANGE_LEN);
        assert_eq!(
            slice,
            whole_animation
                .get(16..48)
                .ok_or("the animation asset is too short")?
        );
        Ok(())
    }

    /// A range that starts past the end of the asset is answered with the
    /// whole asset, as both live grids answer it (`asset-http`, 2026-10-12) —
    /// not with a `416`, and not with an empty success.
    ///
    /// That is what a fetcher must not walk into: it learns where an asset
    /// ends from a partial answer's `Content-Range`, and one that asks for
    /// the bytes after the end instead is sent the asset a second time.
    #[tokio::test]
    async fn a_range_past_the_end_of_an_asset_is_the_whole_asset() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::MESH_ASSET;

        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;
        let whole_mesh = sl_test_assets::mesh::unit_cube_mesh_asset()?;
        let past_the_end = u32::try_from(whole_mesh.len())?;
        running
            .commands
            .send(Command::FetchMesh {
                mesh_id: MESH_ASSET,
                byte_range: Some((past_the_end, past_the_end.saturating_add(63))),
            })
            .await?;
        // Both outcomes are picked up, so a refusal fails the assertion
        // instead of hanging until the deadline.
        let answered = running
            .wait_for(|event| match event {
                Event::AssetTransferFailed { asset_id, .. } if *asset_id == MESH_ASSET.uuid() => {
                    Some(None)
                }
                Event::AssetReceived(fetched) if fetched.id == MESH_ASSET.uuid() => {
                    Some(Some(fetched.data.clone()))
                }
                _ => None,
            })
            .await?;
        assert_eq!(
            answered.as_deref(),
            Some(whole_mesh.as_slice()),
            "a range starting past the end of the asset is the whole asset"
        );
        Ok(())
    }

    /// The animation the catalogue's NPC plays is fetchable over
    /// `ViewerAsset` and decodes as a keyframe motion — so an avatar the
    /// viewer records as animating has a motion it can actually play, rather
    /// than falling back to its own idle.
    #[tokio::test]
    async fn the_npc_animation_asset_is_fetchable_and_decodes() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::NPC_ANIMATION;

        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut running = start_in(vec![region]).await?;
        running
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(NPC_ANIMATION),
                asset_type: sl_proto::AssetType::Animation,
                byte_range: None,
            })
            .await?;
        let bytes = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == NPC_ANIMATION => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(
            bytes,
            sl_test_assets::anim::chest_twist_animation_asset(),
            "the served animation is not the fixture's"
        );
        // The viewer's own decoder is the contract: a motion with a joint that
        // has keyframes to interpolate between.
        let motion = sl_anim::Motion::from_bytes(&bytes)?;
        let joint = motion.joints.first().ok_or("the motion animates nothing")?;
        assert!(joint.rotation_keys.len() >= 2);
        assert!(motion.duration > 0.0);
        Ok(())
    }

    /// A **sound** asset a region was handed is fetchable under whatever id the
    /// fixture filed it under, and arrives byte-identical.
    ///
    /// `AssetType::Sound` had no producer at all until `sl-test-assets::sound`,
    /// so no fixture could put one on a grid; this is the proof that the class
    /// travels the same `ViewerAsset` path every other asset does. That the
    /// bytes are a *playable* Ogg Vorbis tone is pinned where they are written
    /// (`sl-test-assets` decodes them through `symphonium`, the decoder
    /// `sl-audio` plays clips with), so this test does not repeat it.
    #[tokio::test]
    async fn a_sound_asset_is_fetchable_under_its_own_id() -> Result<(), TestError> {
        let sound_id = uuid::Uuid::from_u128(0x50_0000_0001);
        let sound = sl_test_assets::sound::marker_tone(sl_test_assets::sound::tones::MID)?;

        let mut fixture = sl_fake_grid::fixtures::RegionFixture::new();
        let _previous = fixture
            .assets
            .insert(sl_proto::AssetKey::from(sound_id), sound.clone());
        let region = fixture.into_region(RegionConfig::default());

        let mut running = start_in(vec![region]).await?;
        running
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(sound_id),
                asset_type: sl_proto::AssetType::Sound,
                byte_range: None,
            })
            .await?;
        let bytes = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == sound_id => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(bytes, sound, "the served sound is not the fixture's");
        assert_eq!(
            bytes.get(0..4),
            Some(b"OggS".as_slice()),
            "the served sound is not an Ogg stream"
        );
        Ok(())
    }

    /// **The login skeleton and the AIS surface report the same folder
    /// versions**, and an AIS children fetch of a folder lists it.
    ///
    /// A folder version is not a property of either surface: it is a
    /// *relationship between them*. The reference viewer builds its inventory
    /// model from the login skeleton and then reconciles it against AIS, and
    /// when the two disagree it warns, adjusts, and re-fetches — and if the AIS
    /// side never states a usable version at all, it holds the folder at
    /// "unknown" for the whole session and every later update to it fails its
    /// accounting. So a round trip through either surface alone proves nothing
    /// here; this asks both and compares.
    ///
    /// The fetch is `depth = 0`, the reference viewer's ordinary non-recursive
    /// folder fetch, and it must come back as a *listing* — the folder plus its
    /// children — rather than as the folder alone.
    #[tokio::test]
    async fn the_login_skeleton_and_ais_agree_about_folder_versions() -> Result<(), TestError> {
        let (_grid, client, _agent) = connect().await?;
        let LiveSession {
            mut events,
            commands,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        let skeleton = wait_on(&mut events, |event| match event {
            Event::InventorySkeleton(folders) => Some(folders.clone()),
            _ => None,
        })
        .await?;
        assert!(
            skeleton.len() > 1,
            "the stock account's skeleton is only {} folder(s)",
            skeleton.len()
        );

        for folder in &skeleton {
            commands
                .send(Command::Ais3FetchFolderChildren {
                    folder_id: folder.folder_id,
                    depth: 0,
                })
                .await?;
            let fetched = wait_on(&mut events, |event| match event {
                Event::InventoryBulkUpdate { folders, .. } => folders
                    .iter()
                    .find(|candidate| candidate.folder_id == folder.folder_id)
                    .cloned(),
                _ => None,
            })
            .await?;
            assert_eq!(
                fetched.version, folder.version,
                "the login skeleton and AIS disagree about {}'s version",
                folder.name
            );
        }

        // The listing is a listing: fetching the root brings its children back
        // with it, not the root on its own.
        let root = skeleton
            .iter()
            .find(|folder| folder.parent_id.is_none())
            .ok_or("the skeleton names no root")?;
        commands
            .send(Command::Ais3FetchFolderChildren {
                folder_id: root.folder_id,
                depth: 0,
            })
            .await?;
        let children = wait_on(&mut events, |event| match event {
            Event::InventoryBulkUpdate { folders, .. } => {
                let listed: Vec<_> = folders
                    .iter()
                    .filter(|candidate| candidate.parent_id == Some(root.folder_id))
                    .cloned()
                    .collect();
                (!listed.is_empty()).then_some(listed)
            }
            _ => None,
        })
        .await?;
        assert!(
            children.len() > 1,
            "a depth-0 fetch of the root listed only {} child folder(s)",
            children.len()
        );
        run.abort();
        Ok(())
    }

    /// Every **built-in UI sound** — the typing chirp, the money chime, the
    /// teleport whoosh, the snapshot shutter — is served under its real Linden
    /// id from the stock library, and what comes back is the tone that id was
    /// assigned.
    ///
    /// No viewer ships these (the reference's `static_assets` folders hold no
    /// sound at all), so a grid that answers none of them leaves a viewer's own
    /// feedback silent for a whole session: the fetch fails once, the id is
    /// marked unavailable, and nothing ever plays. Comparing against the
    /// fixture bytes rather than only checking for an Ogg header is what makes
    /// this a test of *which* sound is served: the stand-ins differ only by
    /// pitch, and the encoder is deterministic, so the wrong tone under an id
    /// fails here rather than being noticed by ear months later.
    #[tokio::test]
    async fn every_built_in_ui_sound_is_fetchable() -> Result<(), TestError> {
        let mut running = start().await?;
        for (id, expected) in sl_test_assets::builtin::library_sounds()? {
            running
                .commands
                .send(Command::FetchAsset {
                    asset_id: sl_client_tokio::AssetKey::from(id),
                    asset_type: sl_proto::AssetType::Sound,
                    byte_range: None,
                })
                .await?;
            let bytes = running
                .wait_for(|event| match event {
                    Event::AssetReceived(fetched) if fetched.id == id => Some(fetched.data.clone()),
                    _ => None,
                })
                .await?;
            assert_eq!(
                bytes, expected,
                "the built-in UI sound {id} is not the tone it was assigned"
            );
        }
        Ok(())
    }

    /// An EEP **settings** asset a region was handed is fetchable under its own
    /// id, and what comes back decodes into the day cycle the fixture wrote.
    ///
    /// This is the half of EEP the `ExtEnvironment` capability cannot reach:
    /// that path carries a *typed* `EnvironmentSettings` and never produces
    /// asset bytes, so until `sl-test-assets::environment` no fixture could put
    /// an environment in an inventory, offer one, or serve one by id.
    #[tokio::test]
    async fn a_settings_asset_is_fetchable_under_its_own_id() -> Result<(), TestError> {
        let settings_id = uuid::Uuid::from_u128(0x5E_0000_0001);
        let asset = sl_test_assets::environment::day_cycle_asset();

        let mut fixture = sl_fake_grid::fixtures::RegionFixture::new();
        let _previous = fixture
            .assets
            .insert(sl_proto::AssetKey::from(settings_id), asset.clone());
        let region = fixture.into_region(RegionConfig::default());

        let mut running = start_in(vec![region]).await?;
        running
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(settings_id),
                asset_type: sl_proto::AssetType::Settings,
                byte_range: None,
            })
            .await?;
        let bytes = running
            .wait_for(|event| match event {
                Event::AssetReceived(fetched) if fetched.id == settings_id => {
                    Some(fetched.data.clone())
                }
                _ => None,
            })
            .await?;
        assert_eq!(
            bytes, asset,
            "the served settings asset is not the fixture's"
        );
        let decoded = sl_proto::environment_asset_from_bytes(
            sl_test_assets::environment::DAY_CYCLE_NAME,
            &bytes,
        )
        .ok_or("the served bytes are not a settings asset")?;
        assert_eq!(
            decoded,
            sl_proto::EnvironmentAsset::DayCycle(
                Box::new(sl_test_assets::environment::day_cycle())
            )
        );
        Ok(())
    }

    /// One avatar's session, for a test that needs two of them on one grid and
    /// so cannot let each own it (a [`Running`] drops its own grid).
    struct Joined {
        /// The client's root circuit id (for scoped ids).
        circuit: sl_client_tokio::CircuitId,
        /// The client event stream.
        events: mpsc::UnboundedReceiver<Event>,
        /// The client command channel.
        commands: mpsc::Sender<Command>,
        /// This avatar's grid-side session handle, for the fixtures a test
        /// reads off the grid rather than over the wire (the folder a take
        /// files into).
        agent: FakeAgent,
        /// The run-loop task (aborted on teardown).
        run: tokio::task::JoinHandle<Result<(), sl_client_tokio::Error>>,
    }

    impl Drop for Joined {
        fn drop(&mut self) {
            self.run.abort();
        }
    }

    /// Logs `first_name` in against an already-started grid, starts its run
    /// loop and waits for the region handshake.
    async fn join(grid: &FakeGrid, first_name: &str) -> Result<Joined, TestError> {
        // Subscribed before the login, or the notice this login raises is one
        // nobody was listening for.
        let mut logins = grid.logins();
        let request = LoginRequest::new(
            first_name,
            "User",
            "password",
            StartLocation::Last,
            "sl-fake-grid-e2e",
            "0.0",
        );
        let client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request,
        })
        .await?;
        let notice = tokio::time::timeout(WAIT, logins.recv()).await??;
        let agent = grid.agent(&notice).await.ok_or("no live session")?;
        let circuit = client.root_circuit_id().ok_or("no root circuit")?;
        let LiveSession {
            mut events,
            commands,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);
        wait_on(&mut events, |event| {
            matches!(
                event,
                Event::RegionHandshakeComplete | Event::RegionChanged { .. }
            )
            .then_some(())
        })
        .await?;
        Ok(Joined {
            circuit,
            events,
            commands,
            agent,
            run,
        })
    }

    /// Rezzes a cube at `position` from `avatar`'s client and returns the
    /// object the simulator minted for it — the ids the client could not have
    /// known before it asked.
    async fn rez_cube(
        avatar: &mut Joined,
        position: &Vector,
    ) -> Result<sl_client_tokio::Object, TestError> {
        avatar
            .commands
            .send(Command::RezObject {
                shape: sl_client_tokio::PrimShape::cube(position.clone()),
                group_id: None,
            })
            .await?;
        wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) if object.motion.position == *position => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await
    }

    /// Selects `local_id` from `avatar`'s client and returns the full
    /// properties record the simulator answers the selection with.
    ///
    /// A selection is a subscription, not a lock: it is what makes this client
    /// one of the ones told when somebody *else* changes the object.
    async fn select(
        avatar: &mut Joined,
        local_id: sl_client_tokio::RegionLocalObjectId,
        object_id: sl_client_tokio::ObjectKey,
    ) -> Result<sl_client_tokio::ObjectProperties, TestError> {
        avatar
            .commands
            .send(Command::RequestObjectProperties {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    avatar.circuit,
                    local_id,
                )],
            })
            .await?;
        properties_of(avatar, object_id).await
    }

    /// The next full properties record `avatar` is sent for `object_id`,
    /// however it was prompted.
    async fn properties_of(
        avatar: &mut Joined,
        object_id: sl_client_tokio::ObjectKey,
    ) -> Result<sl_client_tokio::ObjectProperties, TestError> {
        wait_on(&mut avatar.events, |event| match event {
            Event::ObjectProperties(properties) if properties.object_id == object_id => {
                Some((**properties).clone())
            }
            _ => None,
        })
        .await
    }

    /// How long a test waits before concluding that a push it must **not**
    /// receive is not coming.
    ///
    /// Every push in these tests is published inside the writing session's own
    /// flush and forwarded by a watcher task on the same loopback grid, so the
    /// real latency is sub-millisecond; the margin is three orders of magnitude
    /// above it and is only there so a loaded machine cannot turn a working
    /// subscription into a passing test.
    const SILENCE: Duration = Duration::from_secs(2);

    /// Asserts `avatar` is sent no properties for `object_id` within
    /// [`SILENCE`] — that it is not on the subscription.
    async fn expect_no_properties(
        avatar: &mut Joined,
        object_id: sl_client_tokio::ObjectKey,
    ) -> Result<(), TestError> {
        let quiet = tokio::time::timeout(SILENCE, async {
            loop {
                let Some(event) = avatar.events.recv().await else {
                    return Ok(());
                };
                if matches!(&event, Event::ObjectProperties(properties)
                    if properties.object_id == object_id)
                {
                    return Err("a deselected client was still sent the object's properties");
                }
            }
        })
        .await;
        match quiet {
            // The wait ran out with nothing matching, which is the pass.
            Err(_elapsed) => Ok(()),
            Ok(result) => result.map_err(Into::into),
        }
    }

    /// A rez is a change to the **region**, not to the rezzing circuit's view
    /// of it: the other avatar standing in the same region is shown the new
    /// object without asking for it, and the derez that takes it away kills it
    /// for both.
    ///
    /// This is what the region-scoped world buys. With a world cloned per
    /// session the first avatar would rez into its own copy and the second
    /// would never hear of it — and neither would the *next* avatar to arrive,
    /// whose arrival burst is read from the same store.
    #[tokio::test]
    async fn a_rez_reaches_the_regions_other_avatar() -> Result<(), TestError> {
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .account(AccountConfig::new("Second", "User", "password"))
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .start()
            .await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;

        let position = Vector {
            x: 140.0,
            y: 128.0,
            z: 26.0,
        };
        // The rezzing client is told directly, in the same breath as the
        // mutation, because it cannot use the object until it knows the ids
        // the simulator chose.
        let rezzed = rez_cube(&mut first, &position).await?;

        // The other avatar is told by the region.
        let seen = wait_on(&mut second.events, |event| match event {
            Event::ObjectAdded(object) if object.full_id == rezzed.full_id => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;
        assert_eq!(seen.local_id, rezzed.local_id);
        assert_eq!(seen.motion.position, position);
        assert_eq!(seen.scale, rezzed.scale);

        // A return files the object in its owner's Lost And Found and says so
        // the way a take does; neither grid answers one with a `DeRezAck`
        // (`book/src/gridspec/building.md`). Both avatars get the kill.
        first
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    first.circuit,
                    rezzed.local_id,
                )],
                destination: sl_client_tokio::DeRezDestination::ReturnToOwner,
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x0DE5)),
                group_id: None,
            })
            .await?;
        // The item and the kill come in either order, and a wait for one
        // throws the other away: the rezzer's two are one wait.
        let (mut filed, mut killed) = (false, false);
        wait_on(&mut first.events, |event| {
            match event {
                Event::InventoryItemCreated { item, .. }
                    if i32::from(item.item_type) == sl_proto::AssetType::Object.to_code() =>
                {
                    filed = true;
                }
                Event::ObjectRemoved { local_id, .. } if local_id.id() == rezzed.local_id => {
                    killed = true;
                }
                _ => {}
            }
            (filed && killed).then_some(())
        })
        .await?;
        wait_on(&mut second.events, |event| match event {
            Event::ObjectRemoved { local_id, .. } if local_id.id() == rezzed.local_id => Some(()),
            _ => None,
        })
        .await?;

        // And the region itself has forgotten it, so the next avatar to arrive
        // is not shown a ghost.
        let held = grid
            .sessions_in(&grid.region_names().first().ok_or("no regions")?.clone())
            .await;
        let session = held.first().ok_or("no live session")?;
        let still_there = session
            .with_world(|world, _sim| world.object_by_local_id(rezzed.local_id))
            .await;
        assert_eq!(
            still_there, None,
            "the region still holds the returned object"
        );
        Ok(())
    }

    /// The next line `avatar` hears whose text is `message`, failing if a
    /// line whose text is `unheard` comes first.
    async fn heard(
        avatar: &mut Joined,
        message: &str,
        unheard: &str,
    ) -> Result<sl_client_tokio::ChatMessage, TestError> {
        let line = wait_on(&mut avatar.events, |event| match event {
            Event::ChatReceived(chat) if chat.message == message || chat.message == unheard => {
                Some((**chat).clone())
            }
            _ => None,
        })
        .await?;
        if line.message == unheard {
            return Err(format!("the avatar heard {unheard:?}").into());
        }
        Ok(line)
    }

    /// Says `message` on `channel` from `avatar`'s client.
    async fn say(
        avatar: &Joined,
        message: &str,
        channel: i32,
        chat_type: sl_client_tokio::ChatType,
    ) -> Result<(), TestError> {
        avatar
            .commands
            .send(Command::Chat {
                message: message.to_owned(),
                chat_type,
                channel: sl_client_tokio::ChatChannel(channel),
            })
            .await?;
        Ok(())
    }

    /// Local chat routed by the region: a say on channel 0 reaches the
    /// speaker (its echo) and the avatar beside it; a line on channel 7
    /// reaches no avatar — only a listen on channel 7 — and a line an object
    /// says reaches the avatars in range, attributed to the object.
    #[tokio::test]
    async fn chat_reaches_avatars_on_channel_0_and_listens_on_any() -> Result<(), TestError> {
        use sl_client_tokio::{ChatSource, ChatType};
        use sl_fake_grid::chat::{Line, ListenFilter};

        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .account(AccountConfig::new("Second", "User", "password"))
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .start()
            .await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;
        let speaker = first.agent.agent_id();

        // A listen on channel 7, in a prim standing beside the two avatars.
        let prim = rez_cube(
            &mut first,
            &Vector {
                x: 130.0,
                y: 128.0,
                z: 26.0,
            },
        )
        .await?;
        let (_listen, mut listened) = first
            .agent
            .listen(
                prim.full_id,
                ListenFilter::channel(sl_client_tokio::ChatChannel(7)),
            )
            .await;

        say(&first, "hidden", 7, ChatType::Normal).await?;
        say(&first, "public", 0, ChatType::Normal).await?;
        // Channel 7 was said first on the same circuit: an avatar that heard
        // it would hear it before the public line.
        let echo = heard(&mut first, "public", "hidden").await?;
        assert_eq!(echo.source, ChatSource::Agent(speaker));
        assert_eq!(echo.from_name, "First User");
        let other = heard(&mut second, "public", "hidden").await?;
        assert_eq!(other.source, ChatSource::Agent(speaker));
        let hidden = tokio::time::timeout(WAIT, listened.recv())
            .await?
            .ok_or("the listen was dropped")?;
        assert_eq!(hidden.message, "hidden");
        assert_eq!(hidden.source, ChatSource::Agent(speaker));
        assert!(
            listened.try_recv().is_err(),
            "a channel-7 listen does not hear channel 0"
        );

        // The object speaks, on the path an avatar's line takes.
        second
            .agent
            .say(Line {
                source: ChatSource::Object(prim.full_id),
                from_name: "Object".to_owned(),
                owner_id: speaker.uuid(),
                chat_type: ChatType::Normal,
                channel: sl_client_tokio::ChatChannel(0),
                position: prim.motion.position.clone(),
                message: "from the prim".to_owned(),
            })
            .await;
        for avatar in [&mut first, &mut second] {
            let line = heard(avatar, "from the prim", "hidden").await?;
            assert_eq!(line.source, ChatSource::Object(prim.full_id));
        }
        Ok(())
    }

    /// What each viewer is told it may do with a prim is its own: the rezzer
    /// owns it and may edit it, the region's other avatar is told that
    /// somebody owns it, that it may be transferred, and — Second Life's way —
    /// that its owner may modify it.
    #[tokio::test]
    async fn a_rezzed_prim_is_the_rezzers_to_edit_and_nobody_elses() -> Result<(), TestError> {
        use sl_proto::prim_flags;

        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .account(AccountConfig::new("Second", "User", "password"))
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .start()
            .await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;
        let position = Vector {
            x: 140.0,
            y: 128.0,
            z: 26.0,
        };
        let rezzed = rez_cube(&mut first, &position).await?;
        let seen = wait_on(&mut second.events, |event| match event {
            Event::ObjectAdded(object) if object.full_id == rezzed.full_id => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;
        let permission_bits = prim_flags::OBJECT_MODIFY
            | prim_flags::OBJECT_COPY
            | prim_flags::OBJECT_ANY_OWNER
            | prim_flags::OBJECT_YOU_OWNER
            | prim_flags::OBJECT_MOVE
            | prim_flags::OBJECT_TRANSFER
            | prim_flags::OBJECT_OWNER_MODIFY;
        assert_eq!(
            rezzed.update_flags & permission_bits,
            permission_bits,
            "the rezzer may do anything with its prim"
        );
        // Told only that the prim may be transferred and — on Second Life,
        // the flavour this grid imitates by default — that its owner may
        // modify it (`object-edit-stranger`, `book/src/gridspec/building.md`).
        assert_eq!(
            seen.update_flags & permission_bits,
            prim_flags::OBJECT_ANY_OWNER
                | prim_flags::OBJECT_TRANSFER
                | prim_flags::OBJECT_OWNER_MODIFY,
            "the other avatar may do nothing with it"
        );
        Ok(())
    }

    /// A grid serving two accounts in one region.
    async fn two_avatar_grid() -> Result<FakeGrid, TestError> {
        Ok(FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password").estate_manager())
            .account(AccountConfig::new("Second", "User", "password"))
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .start()
            .await?)
    }

    /// [`two_avatar_grid`], imitating `imitates`.
    async fn two_avatar_grid_imitating(imitates: ImitatedGrid) -> Result<FakeGrid, TestError> {
        Ok(FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password").estate_manager())
            .account(AccountConfig::new("Second", "User", "password"))
            .imitates(imitates)
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .start()
            .await?)
    }

    /// **Second Life pushes a ban line by the camera**: a resident whose
    /// camera looks at a parcel that keeps it out from a few metres away is
    /// pushed that parcel's record under the not-on-the-list sequence id
    /// twice a second, wherever its avatar stands, and nothing once the
    /// camera looks away (`ban-line-trigger`, aditi, 2026-10-28). OpenSim
    /// pushes it by the avatar's movement, so the camera alone brings
    /// nothing there.
    #[tokio::test]
    async fn the_camera_brings_the_ban_line_on_second_life_only() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::closed_parcel::{CLOSED_PARCEL_LOCAL_ID, closed_parcel};
        let looking_east = |x: f32| sl_client_tokio::Camera {
            center: Vector {
                x,
                y: 128.0,
                z: 27.0,
            },
            at_axis: Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            left_axis: Vector {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            up_axis: Vector {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
        };
        let ban_line = |event: &Event| match event {
            Event::ParcelProperties(parcel) if parcel.sequence_id < 0 => {
                Some((parcel.sequence_id, parcel.local_id))
            }
            _other => None,
        };
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let holder = sl_client_tokio::AgentKey::from(uuid::Uuid::from_u128(0x0C10_5ED0));
            let grid = FakeGridBuilder::new()
                .account(AccountConfig::new("Second", "User", "password"))
                .imitates(imitates)
                .event_queue_hold(Duration::from_secs(2))
                .region(closed_parcel(holder, None).into_region(RegionConfig::default()))
                .start()
                .await?;
            let mut resident = join(&grid, "Second").await?;
            resident
                .commands
                .send(Command::SetCamera(looking_east(166.0)))
                .await?;
            let seen = tokio::time::timeout(Duration::from_secs(4), async {
                while let Some(event) = resident.events.recv().await {
                    if let Some(line) = ban_line(&event) {
                        return Some(line);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();
            if imitates == ImitatedGrid::SecondLife {
                assert_eq!(
                    seen,
                    Some((
                        sl_fake_grid::parcel_access::NOT_ON_LIST_SEQUENCE_ID,
                        CLOSED_PARCEL_LOCAL_ID
                    ))
                );
                // Turned away: after a straggler, nothing.
                resident
                    .commands
                    .send(Command::SetCamera(looking_east(100.0)))
                    .await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                while resident.events.try_recv().is_ok() {}
                let after = tokio::time::timeout(Duration::from_secs(2), async {
                    while let Some(event) = resident.events.recv().await {
                        if ban_line(&event).is_some() {
                            return;
                        }
                    }
                })
                .await;
                assert!(
                    after.is_err(),
                    "a ban line came with the camera turned away"
                );
            } else {
                assert_eq!(seen, None, "OpenSim pushed a ban line for a camera");
            }
            resident.run.abort();
        }
        Ok(())
    }

    /// **The telehub is an estate manager's to set up**, answered after every
    /// command with the record as it then stands (OpenSim's
    /// `HandleOnEstateManageTelehub`), while a resident is answered with
    /// nothing (`estate`, `refuse_telehub`); and on OpenSim anybody may set
    /// home on the parcel holding it, where only the land's owner and the
    /// estate's managers could before.
    #[tokio::test]
    async fn an_estate_manager_sets_up_the_telehub() -> Result<(), TestError> {
        let grid = two_avatar_grid_imitating(ImitatedGrid::OpenSim).await?;
        let mut manager = join(&grid, "First").await?;
        let mut resident = join(&grid, "Second").await?;
        let telehub_info = |event: &Event| match event {
            Event::TelehubInfo(info) => Some(info.clone()),
            _other => None,
        };
        let home_answer = |event: &Event| match event {
            Event::HomeLocationAnswered(answer) => Some(answer.success),
            _other => None,
        };
        let set_home = async |commands: mpsc::Sender<Command>| {
            commands
                .send(Command::SetStartLocation {
                    slot: sl_client_tokio::StartLocationSlot::Home,
                    position: RegionCoordinates::new(30.0, 40.0, 25.0),
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                })
                .await
        };

        resident.commands.send(Command::RequestTelehubInfo).await?;
        let refused = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(event) = resident.events.recv().await {
                if matches!(event, Event::TelehubInfo(_)) {
                    return;
                }
            }
        })
        .await;
        assert!(refused.is_err(), "a resident was told the telehub");
        set_home(resident.commands.clone()).await?;
        assert!(
            !wait_on(&mut resident.events, home_answer).await?,
            "a resident set home on land it does not own, with no telehub"
        );

        manager.commands.send(Command::RequestTelehubInfo).await?;
        let none = wait_on(&mut manager.events, telehub_info).await?;
        assert_eq!((none.object_id, none.spawn_points.len()), (None, 0));

        let hub = sl_client_tokio::ScopedObjectId::new(
            manager.circuit,
            sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_LOCAL_ID,
        );
        manager
            .commands
            .send(Command::ConnectTelehub {
                object_local_id: hub,
            })
            .await?;
        let connected = wait_on(&mut manager.events, telehub_info).await?;
        assert_eq!(
            connected.object_id,
            Some(sl_fake_grid::scenario::stock_scripted_object())
        );
        assert_eq!(
            connected.position,
            sl_fake_grid::scenario::STOCK_SCRIPTED_OBJECT_POSITION
        );
        manager
            .commands
            .send(Command::AddTelehubSpawnPoint {
                object_local_id: hub,
            })
            .await?;
        let spawned = wait_on(&mut manager.events, telehub_info).await?;
        assert_eq!(spawned.spawn_points.len(), 1);

        set_home(resident.commands.clone()).await?;
        assert!(
            wait_on(&mut resident.events, home_answer).await?,
            "a resident could not set home on the telehub's parcel"
        );

        manager
            .commands
            .send(Command::RemoveTelehubSpawnPoint { spawn_index: 0 })
            .await?;
        let removed = wait_on(&mut manager.events, telehub_info).await?;
        assert_eq!(removed.spawn_points.len(), 0);
        manager.commands.send(Command::DisconnectTelehub).await?;
        let gone = wait_on(&mut manager.events, telehub_info).await?;
        assert_eq!(gone.object_id, None);
        Ok(())
    }

    /// The two residents of one region are shown each other, as both live
    /// grids show them (`avatar-presence` and `animations`, 2026-10-08 and
    /// 2026-10-19): the one already there is in the newcomer's arrival burst,
    /// the newcomer is streamed to the other — its object, its appearance, its
    /// animations — an animation it starts reaches the other under the same
    /// number in the shape of a statement to somebody else, and its logout
    /// kills its object for the other.
    #[tokio::test]
    async fn the_regions_residents_are_shown_to_each_other() -> Result<(), TestError> {
        let clap =
            sl_proto::AnimationKey::from(uuid::uuid!("9b0c1c4e-8ac7-7969-1494-28c874c4f668"));
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatar_grid_imitating(imitates).await?;
            let mut first = join(&grid, "First").await?;
            let first_id = first.agent.agent_id();
            let mut second = join(&grid, "Second").await?;
            let second_id = second.agent.agent_id();
            let body_of = |agent: sl_types::key::AgentKey| {
                move |event: &Event| match event {
                    Event::ObjectAdded(object)
                        if object.full_id == sl_types::key::ObjectKey::from(agent.uuid()) =>
                    {
                        Some((**object).clone())
                    }
                    _other => None,
                }
            };
            let looks = |agent: sl_types::key::AgentKey| {
                move |event: &Event| match event {
                    Event::AvatarAppearance(appearance) if appearance.avatar_id == agent => {
                        Some(())
                    }
                    _other => None,
                }
            };
            let animated = |agent: sl_types::key::AgentKey| {
                move |event: &Event| match event {
                    Event::AvatarAnimation {
                        avatar_id,
                        animations,
                        physical_events,
                    } if *avatar_id == agent => Some((animations.clone(), physical_events.clone())),
                    _other => None,
                }
            };
            // The newcomer's burst names the one already there, in order.
            let theirs = wait_on(&mut second.events, body_of(first_id)).await?;
            assert_eq!(theirs.pcode, sl_proto::pcode::AVATAR, "{imitates:?}");
            assert!(theirs.name_value.contains("FirstName STRING RW SV First"));
            wait_on(&mut second.events, looks(first_id)).await?;
            let _stand = wait_on(&mut second.events, animated(first_id)).await?;
            // The one already there is streamed the newcomer.
            let newcomer = wait_on(&mut first.events, body_of(second_id)).await?;
            wait_on(&mut first.events, looks(second_id)).await?;
            let _stand = wait_on(&mut first.events, animated(second_id)).await?;

            second.commands.send(Command::PlayAnimation(clap)).await?;
            let with_clap = |agent| {
                let animated = animated(agent);
                move |event: &Event| {
                    animated(event).filter(|(animations, _events)| {
                        animations.iter().any(|entry| entry.anim_id == clap.uuid())
                    })
                }
            };
            let (own, _own_events) = wait_on(&mut second.events, with_clap(second_id)).await?;
            let (seen, seen_events) = wait_on(&mut first.events, with_clap(second_id)).await?;
            let numbers = |animations: &[sl_proto::PlayingAnimation]| -> Vec<(uuid::Uuid, i32)> {
                animations
                    .iter()
                    .map(|entry| (entry.anim_id, entry.sequence_id))
                    .collect()
            };
            assert_eq!(numbers(&seen), numbers(&own), "{imitates:?}");
            let sources: Vec<Option<sl_types::key::ObjectKey>> =
                seen.iter().map(|entry| entry.source_id).collect();
            let (expected_sources, expected_events): (_, Vec<Vec<u8>>) = match imitates {
                ImitatedGrid::SecondLife => (
                    vec![
                        Some(sl_types::key::ObjectKey::from(uuid::Uuid::nil())),
                        None,
                    ],
                    vec![Vec::new()],
                ),
                ImitatedGrid::OpenSim => (vec![None, None], Vec::new()),
            };
            assert_eq!(sources, expected_sources, "{imitates:?}");
            assert_eq!(seen_events, expected_events, "{imitates:?}");

            second.commands.send(Command::Logout).await?;
            wait_on(&mut first.events, |event| match event {
                Event::ObjectRemoved { local_id, .. } if local_id.id == newcomer.local_id => {
                    Some(())
                }
                _other => None,
            })
            .await?;
        }
        Ok(())
    }

    /// Two accounts, First and Second, imitating `imitates`, on `regions`.
    async fn two_avatars_on(
        imitates: ImitatedGrid,
        regions: Vec<RegionConfig>,
    ) -> Result<FakeGrid, TestError> {
        let mut builder = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .account(AccountConfig::new("Second", "User", "password"))
            .imitates(imitates)
            .event_queue_hold(Duration::from_secs(2));
        for region in regions {
            builder = builder.region(region);
        }
        Ok(builder.start().await?)
    }

    /// Whether `event` is `agent`'s avatar object, full or terse, in the
    /// region `region` — any region for `None`.
    fn avatar_update(
        event: &Event,
        agent: sl_types::key::AgentKey,
        region: Option<sl_proto::RegionHandle>,
    ) -> Option<sl_proto::Object> {
        match event {
            Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                if object.full_id.uuid() == agent.uuid()
                    && region.is_none_or(|region| object.region_handle == region) =>
            {
                Some((**object).clone())
            }
            _other => None,
        }
    }

    /// A resident walking is moved for the region's other viewer as for its
    /// own, by the updates it is sent itself, and the other's coarse feed
    /// lists it beside the agent's own entry.
    #[tokio::test]
    async fn a_walking_resident_moves_for_the_other_and_is_listed_coarsely() -> Result<(), TestError>
    {
        use sl_proto::ControlFlags;
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatars_on(imitates, vec![RegionConfig::default()]).await?;
            let mut first = join(&grid, "First").await?;
            let first_id = first.agent.agent_id();
            let second = join(&grid, "Second").await?;
            let second_id = second.agent.agent_id();
            let start = wait_on(&mut first.events, |event| {
                avatar_update(event, second_id, None)
            })
            .await?
            .motion
            .position;
            second
                .commands
                .send(Command::SetControls(ControlFlags::AT_POS))
                .await?;
            // Walked a few metres east, as the other is shown it.
            wait_on(&mut first.events, |event| {
                avatar_update(event, second_id, None)
                    .filter(|object| object.motion.position.x > start.x + 3.0)
            })
            .await?;
            second
                .commands
                .send(Command::SetControls(ControlFlags::empty()))
                .await?;
            let listed = wait_on(&mut first.events, |event| match event {
                Event::CoarseLocationUpdate { locations, you, .. } => {
                    let agents: Vec<sl_types::key::AgentKey> =
                        locations.iter().map(|location| location.agent_id).collect();
                    let both = agents.contains(&second_id) && agents.contains(&first_id);
                    both.then_some((agents, *you))
                }
                _other => None,
            })
            .await?;
            let (agents, you) = listed;
            assert_eq!(
                you.and_then(|you| agents.get(you)).copied(),
                Some(first_id),
                "{imitates:?}: `You` is the agent's own entry"
            );
        }
        Ok(())
    }

    /// A tracked friend is pointed at by the coarse feed while it is in the
    /// region, and neither pointed at nor listed once it is in another, whether
    /// it left while it was tracked or was gone before: an entry's position is
    /// within the region of the feed, so it would put the friend there.
    /// `FindAgent` says where it is meanwhile.
    #[tokio::test]
    async fn a_tracked_friend_in_another_region_is_not_listed_coarsely() -> Result<(), TestError> {
        let far = RegionConfig {
            name: "Far Region".to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_add(10),
            ..RegionConfig::default()
        };
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .account(AccountConfig::new("Second", "User", "password"))
            .friends(("First", "User"), ("Second", "User"))
            .imitates(ImitatedGrid::SecondLife)
            .event_queue_hold(Duration::from_secs(2))
            .region(RegionConfig::default())
            .region(far)
            .start()
            .await?;
        let far = grid.region_handle("Far Region").ok_or("no far region")?;
        let mut first = join(&grid, "First").await?;
        let first_id = first.agent.agent_id();
        let mut second = join(&grid, "Second").await?;
        let second_id = second.agent.agent_id();
        // Whom a coarse update lists besides the agent, and whom it points at.
        let coarse = |event: &Event| match event {
            Event::CoarseLocationUpdate {
                locations, prey, ..
            } => Some((
                locations
                    .iter()
                    .any(|location| location.agent_id == second_id),
                prey.and_then(|prey| locations.get(prey))
                    .map(|location| location.agent_id),
            )),
            _other => None,
        };

        first
            .commands
            .send(Command::TrackAgent { prey_id: second_id })
            .await?;
        wait_on(&mut first.events, |event| {
            coarse(event).filter(|seen| *seen == (true, Some(second_id)))
        })
        .await?;

        second
            .commands
            .send(Command::Teleport {
                region_handle: far,
                position: RegionCoordinates::new(70.0, 200.0, 26.0),
                look_at: Vector {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            })
            .await?;
        wait_on(&mut second.events, |event| {
            matches!(event, Event::RegionChanged { region_handle, .. } if *region_handle == far)
                .then_some(())
        })
        .await?;
        wait_on(&mut first.events, |event| {
            coarse(event).filter(|seen| *seen == (false, None))
        })
        .await?;

        // Tracked anew from here, as a pick on the map does. The grid takes
        // the two questions in order, so the answer to the second says that
        // the first was heard.
        first
            .commands
            .send(Command::TrackAgent { prey_id: second_id })
            .await?;
        first
            .commands
            .send(Command::FindAgent {
                hunter: first_id,
                prey: second_id,
            })
            .await?;
        let found = wait_on(&mut first.events, |event| match event {
            Event::FindAgentReply { locations, .. } => Some(locations.clone()),
            _other => None,
        })
        .await?;
        let (west, south) = far.global_coordinates();
        assert_eq!(
            found,
            vec![(f64::from(west) + 70.0, f64::from(south) + 200.0)]
        );
        for _update in 0..2 {
            let seen = wait_on(&mut first.events, coarse).await?;
            assert_eq!(seen, (false, None));
        }
        Ok(())
    }

    /// A resident who walks into the region next door is taken out of the
    /// stream of the region it left and shown down the child circuit a viewer
    /// holds next door — killed here, a full object there, and listed in that
    /// region's own coarse feed (`avatar-presence`, 2026-10-08).
    #[tokio::test]
    async fn a_resident_next_door_is_shown_down_the_child_circuit() -> Result<(), TestError> {
        let grid = two_avatars_on(
            ImitatedGrid::OpenSim,
            vec![RegionConfig::default(), adjacent_east_region()],
        )
        .await?;
        let east = grid
            .region_handle("Fake Region East")
            .ok_or("no east region")?;
        let mut first = join(&grid, "First").await?;
        wait_on(&mut first.events, |event| match event {
            Event::GenericMessage(generic)
                if sl_fake_grid::neighbour_marker_region(generic).as_deref()
                    == Some("Fake Region East") =>
            {
                Some(())
            }
            _other => None,
        })
        .await?;
        let second = join(&grid, "Second").await?;
        let second_id = second.agent.agent_id();
        let here = wait_on(&mut first.events, |event| {
            avatar_update(event, second_id, None)
        })
        .await?;
        assert_ne!(here.region_handle, east);
        let _destination = grid
            .cross_agent(
                &second.agent,
                "Fake Region East",
                RegionCoordinates::new(2.0, 128.0, 26.0),
                Vector {
                    x: 3.2,
                    y: 0.0,
                    z: 0.0,
                },
            )
            .await?;
        let (mut killed, mut there, mut listed) = (false, false, false);
        wait_on(&mut first.events, |event| {
            match event {
                Event::ObjectRemoved { local_id, .. } if local_id.id == here.local_id => {
                    killed = true;
                }
                Event::CoarseLocationUpdate {
                    locations,
                    you,
                    region_handle,
                    ..
                } if *region_handle == east => {
                    listed |= locations
                        .iter()
                        .any(|location| location.agent_id == second_id);
                    assert_eq!(*you, None, "the agent stands in another region");
                }
                other => there |= avatar_update(other, second_id, Some(east)).is_some(),
            }
            (killed && there && listed).then_some(())
        })
        .await?;
        Ok(())
    }

    /// OpenSim hides a resident standing on a parcel that turned off *avatars
    /// on other parcels can see* from a viewer not on it — killed as it
    /// steps in, sent whole again as it steps out — and Second Life, whose
    /// answer was not measured, hides nobody (`parcel-privacy`, 2026-10-08).
    #[tokio::test]
    async fn a_private_parcel_hides_its_resident_from_outside() -> Result<(), TestError> {
        use sl_proto::ControlFlags;
        for imitates in [ImitatedGrid::OpenSim, ImitatedGrid::SecondLife] {
            let grid = two_avatars_on(imitates, vec![two_parcels(false, None)]).await?;
            let mut first = join(&grid, "First").await?;
            let mut second = join(&grid, "Second").await?;
            let second_id = second.agent.agent_id();
            let body = wait_on(&mut first.events, |event| {
                avatar_update(event, second_id, None)
            })
            .await?;
            first
                .agent
                .with_world(|world, _sim| {
                    for parcel in &mut world.parcels {
                        if parcel.local_id.0 == 2 {
                            parcel.see_avs = Some(false);
                        }
                    }
                })
                .await;
            second
                .commands
                .send(Command::SetControls(ControlFlags::AT_POS))
                .await?;
            // Over the parcel line at x = 136, and a few metres on, by its own
            // viewer's updates.
            wait_on(&mut second.events, |event| {
                avatar_update(event, second_id, None)
                    .filter(|object| object.motion.position.x > 140.0)
            })
            .await?;
            // What the other viewer was sent meanwhile, the last of it given
            // time to land.
            tokio::time::sleep(Duration::from_millis(500)).await;
            let mut hidden = false;
            while let Ok(event) = first.events.try_recv() {
                hidden |= matches!(event, Event::ObjectRemoved { local_id, .. }
                    if local_id.id == body.local_id);
            }
            assert_eq!(
                hidden,
                imitates == ImitatedGrid::OpenSim,
                "{imitates:?}: whether the resident on the private parcel was killed"
            );
            second
                .commands
                .send(Command::SetControls(ControlFlags::AT_NEG))
                .await?;
            wait_on(&mut first.events, |event| {
                avatar_update(event, second_id, None)
                    .filter(|object| object.motion.position.x < 134.0)
            })
            .await?;
            second
                .commands
                .send(Command::SetControls(ControlFlags::empty()))
                .await?;
        }
        Ok(())
    }

    /// The `AttachItemID` name-value a worn object carries for `item`.
    fn worn_as(item: sl_client_tokio::InventoryKey) -> String {
        format!("AttachItemID STRING RW SV {item}")
    }

    /// Wears `item` from `avatar`'s inventory on `point`, replacing what is
    /// there, and returns the object the region puts on its avatar.
    async fn wear(
        avatar: &mut Joined,
        item: &sl_client_tokio::InventoryItem,
        point: sl_proto::AttachmentPoint,
    ) -> Result<sl_client_tokio::Object, TestError> {
        avatar
            .commands
            .send(Command::RezAttachment(sl_proto::RezAttachment {
                item_id: item.item_id,
                owner_id: avatar.agent.agent_id().uuid(),
                attachment_point: point,
                mode: sl_proto::AttachmentMode::Replace,
                name: item.name.clone(),
                description: item.description.clone(),
            }))
            .await?;
        let named = worn_as(item.item_id);
        wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                if object.name_value == named && object.attachment_point_id().is_some() =>
            {
                Some((**object).clone())
            }
            _other => None,
        })
        .await
    }

    /// An item worn from the inventory, as both grids wear one
    /// (`attachments`, 2026-10-20): the object on the point asked, under its
    /// `AttachItemID`, its owner stated nil; the region's other resident is
    /// shown it after the wearer's body and never a HUD; and the next login
    /// puts it back on unasked.
    #[tokio::test]
    async fn a_worn_item_is_shown_to_the_other_and_put_back_at_the_next_login()
    -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatars_on(imitates, vec![RegionConfig::default()]).await?;
            let mut first = join(&grid, "First").await?;
            let first_id = first.agent.agent_id();
            let cube = take_a_donor_item(
                &mut first,
                &Vector {
                    x: 130.0,
                    y: 128.0,
                    z: 26.0,
                },
            )
            .await?;
            let worn = wear(&mut first, &cube, sl_proto::AttachmentPoint::Chest).await?;
            assert_eq!(
                worn.attachment_point_id(),
                Some(sl_proto::AttachmentPoint::Chest.to_code()),
                "{imitates:?}"
            );
            assert!(
                worn.owner_id.is_nil(),
                "{imitates:?}: a worn object states no owner"
            );
            let hud_item = take_a_donor_item(
                &mut first,
                &Vector {
                    x: 131.0,
                    y: 128.0,
                    z: 26.0,
                },
            )
            .await?;
            let hud = wear(&mut first, &hud_item, sl_proto::AttachmentPoint::HudCenter2).await?;

            let mut second = join(&grid, "Second").await?;
            let mut body_at = None;
            let mut worn_at = None;
            let mut index = 0_usize;
            let mut hud_seen = false;
            wait_on(&mut second.events, |event| {
                index += 1;
                if let Event::ObjectAdded(object) | Event::ObjectUpdated(object) = event {
                    if object.full_id.uuid() == first_id.uuid() {
                        body_at.get_or_insert(index);
                    }
                    if object.full_id == worn.full_id {
                        worn_at.get_or_insert(index);
                    }
                    hud_seen |= object.full_id == hud.full_id;
                }
                worn_at.map(|_seen| ())
            })
            .await?;
            assert!(
                body_at.is_some_and(|body| worn_at.is_some_and(|worn| body < worn)),
                "{imitates:?}: the body ({body_at:?}) before what it wears ({worn_at:?})"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
            while let Ok(event) = second.events.try_recv() {
                if let Event::ObjectAdded(object) | Event::ObjectUpdated(object) = &event {
                    hud_seen |= object.full_id == hud.full_id;
                }
            }
            assert!(!hud_seen, "{imitates:?}: another's HUD is never shown");

            first.commands.send(Command::Logout).await?;
            wait_on(&mut first.events, |event| {
                matches!(event, Event::LoggedOut | Event::Disconnected(_)).then_some(())
            })
            .await
            .ok();
            drop(first);
            let mut again = join(&grid, "First").await?;
            let named = worn_as(cube.item_id);
            let back = wait_on(&mut again.events, |event| match event {
                Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                    if object.name_value == named =>
                {
                    Some((**object).clone())
                }
                _other => None,
            })
            .await?;
            assert_eq!(
                back.attachment_point_id(),
                Some(sl_proto::AttachmentPoint::Chest.to_code()),
                "{imitates:?}: put back where it was worn"
            );
        }
        Ok(())
    }

    /// Taking off, as both grids answer it (`attachments`, 2026-10-20): a
    /// detach kills the object for both viewers and restates its item — on
    /// the event queue on Second Life, over UDP on OpenSim; a take-off by the
    /// item restates nothing; a drop puts the object back in the world under
    /// the same ids with no name-values and removes the item; and a wear of an
    /// item nobody has puts nothing on, with Second Life's alert.
    #[tokio::test]
    async fn worn_items_come_off_as_both_grids_take_them_off() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatars_on(imitates, vec![RegionConfig::default()]).await?;
            let mut first = join(&grid, "First").await?;
            let mut second = join(&grid, "Second").await?;
            let cube = take_a_donor_item(
                &mut first,
                &Vector {
                    x: 130.0,
                    y: 128.0,
                    z: 26.0,
                },
            )
            .await?;
            let scoped = |avatar: &Joined, local_id| {
                sl_client_tokio::ScopedObjectId::new(avatar.circuit, local_id)
            };
            let killed = |local_id: sl_proto::RegionLocalObjectId| {
                move |event: &Event| match event {
                    Event::ObjectRemoved { local_id: id, .. } if id.id == local_id => Some(()),
                    _other => None,
                }
            };

            let worn = wear(&mut first, &cube, sl_proto::AttachmentPoint::Chest).await?;
            first
                .commands
                .send(Command::DetachObjects {
                    local_ids: vec![scoped(&first, worn.local_id)],
                })
                .await?;
            let mut saved = false;
            let restated = wait_on(&mut first.events, |event| match event {
                Event::InventoryBulkUpdate { items, .. }
                    if items.iter().any(|item| item.item_id == cube.item_id) =>
                {
                    Some("bulk")
                }
                Event::InventoryItemCreated { item, .. } if item.item_id == cube.item_id => {
                    Some("udp")
                }
                Event::AssetSavedIntoInventory { item_id, .. } if *item_id == cube.item_id => {
                    saved = true;
                    None
                }
                _other => None,
            })
            .await?;
            assert_eq!(
                restated,
                match imitates {
                    ImitatedGrid::SecondLife => "bulk",
                    ImitatedGrid::OpenSim => "udp",
                },
                "{imitates:?}"
            );
            // Second Life's word that the object is stored again
            // (`rlv_worn_object`, 2026-12-20), sent right behind the kill;
            // OpenSim sends none, and its restatement follows the kill too.
            if imitates == ImitatedGrid::SecondLife && !saved {
                wait_on(&mut first.events, |event| match event {
                    Event::AssetSavedIntoInventory { item_id, .. } if *item_id == cube.item_id => {
                        Some(())
                    }
                    _other => None,
                })
                .await?;
            }
            if imitates == ImitatedGrid::OpenSim {
                assert!(!saved, "OpenSim never says an object was saved");
            }
            wait_on(&mut second.events, killed(worn.local_id)).await?;

            let again = wear(&mut first, &cube, sl_proto::AttachmentPoint::Chest).await?;
            first
                .commands
                .send(Command::DetachAttachmentIntoInventory {
                    item_id: cube.item_id,
                })
                .await?;
            wait_on(&mut first.events, killed(again.local_id)).await?;

            let dropped = wear(&mut first, &cube, sl_proto::AttachmentPoint::Chest).await?;
            first
                .commands
                .send(Command::DropAttachments {
                    local_ids: vec![scoped(&first, dropped.local_id)],
                })
                .await?;
            let mut put_down = None;
            let mut removed = false;
            wait_on(&mut first.events, |event| {
                match event {
                    Event::ObjectUpdated(object) | Event::ObjectAdded(object)
                        if object.full_id == dropped.full_id && object.parent_id.0 == 0 =>
                    {
                        put_down = Some((**object).clone());
                    }
                    Event::InventoryItemsRemoved { items } => {
                        removed |= items.contains(&cube.item_id);
                    }
                    _other => {}
                }
                (put_down.is_some() && removed).then_some(())
            })
            .await?;
            let put_down = put_down.ok_or("never put down")?;
            assert_eq!(
                put_down.local_id, dropped.local_id,
                "{imitates:?}: the same ids"
            );
            assert!(
                put_down.name_value.is_empty(),
                "{imitates:?}: no name-values"
            );

            first
                .commands
                .send(Command::RezAttachment(sl_proto::RezAttachment {
                    item_id: sl_client_tokio::InventoryKey::from(uuid::Uuid::from_u128(0xBAD)),
                    owner_id: first.agent.agent_id().uuid(),
                    attachment_point: sl_proto::AttachmentPoint::Chest,
                    mode: sl_proto::AttachmentMode::Add,
                    name: String::new(),
                    description: String::new(),
                }))
                .await?;
            if imitates == ImitatedGrid::SecondLife {
                wait_on(&mut first.events, |event| match event {
                    Event::AlertMessage { message, .. }
                        if message == "Attempt to rez an object failed." =>
                    {
                        Some(())
                    }
                    _other => None,
                })
                .await?;
            }
        }
        Ok(())
    }

    /// What is worn goes with its wearer to the region next door and back,
    /// under the same full id and a new local id in each region — and back in
    /// the region it left, under the local id it had there on OpenSim, a new
    /// one on Second Life (`attachments`, 2026-10-20).
    #[tokio::test]
    async fn a_worn_item_travels_next_door_and_back() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatars_on(
                imitates,
                vec![RegionConfig::default(), adjacent_east_region()],
            )
            .await?;
            let home = grid.region_handle("Fake Region").ok_or("no home region")?;
            let east = grid
                .region_handle("Fake Region East")
                .ok_or("no east region")?;
            let mut first = join(&grid, "First").await?;
            wait_on(&mut first.events, |event| match event {
                Event::GenericMessage(generic)
                    if sl_fake_grid::neighbour_marker_region(generic).as_deref()
                        == Some("Fake Region East") =>
                {
                    Some(())
                }
                _other => None,
            })
            .await?;
            let cube = take_a_donor_item(
                &mut first,
                &Vector {
                    x: 130.0,
                    y: 128.0,
                    z: 26.0,
                },
            )
            .await?;
            let worn = wear(&mut first, &cube, sl_proto::AttachmentPoint::Chest).await?;
            let mut there = None;
            for (region, at) in [(east, (70.0, 128.0, 26.0)), (home, (128.0, 128.0, 26.0))] {
                first
                    .commands
                    .send(Command::Teleport {
                        region_handle: region,
                        position: RegionCoordinates::new(at.0, at.1, at.2),
                        look_at: Vector {
                            x: 1.0,
                            y: 0.0,
                            z: 0.0,
                        },
                    })
                    .await?;
                let arrived = wait_on(&mut first.events, |event| match event {
                    Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                        if object.full_id == worn.full_id && object.region_handle == region =>
                    {
                        Some((**object).clone())
                    }
                    _other => None,
                })
                .await?;
                assert_eq!(arrived.name_value, worn_as(cube.item_id), "{imitates:?}");
                assert!(
                    arrived.attachment_point_id().is_some(),
                    "{imitates:?}: still worn"
                );
                if region == east {
                    assert_ne!(arrived.local_id, worn.local_id, "{imitates:?}");
                    there = Some(arrived.local_id);
                } else {
                    assert_ne!(Some(arrived.local_id), there, "{imitates:?}");
                    assert_eq!(
                        arrived.local_id == worn.local_id,
                        imitates == ImitatedGrid::OpenSim,
                        "{imitates:?}: back under the id it had here"
                    );
                }
            }
        }
        Ok(())
    }

    /// An estate manager's region message and restart reach both avatars in
    /// each grid's form: OpenSim's agent alerts with a leading `/`, a restart
    /// keyed on Second Life — and the client reads either restart into the one
    /// [`RegionRestartNotice`](sl_client_tokio::RegionRestartNotice).
    #[tokio::test]
    async fn estate_notices_reach_the_region_in_each_grids_form() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatar_grid_imitating(imitates).await?;
            let mut first = join(&grid, "First").await?;
            let mut second = join(&grid, "Second").await?;
            first
                .commands
                .send(Command::SendRegionMessage {
                    message: "hello region".to_owned(),
                })
                .await?;
            for (who, avatar) in [("the sender", &mut first), ("the other", &mut second)] {
                let text = wait_on(&mut avatar.events, |event| match event {
                    Event::AgentAlertMessage {
                        message,
                        modal: false,
                        ..
                    } => Some(message.clone()),
                    _ => None,
                })
                .await?;
                assert_eq!(text, "/hello region", "{imitates:?}: {who}");
            }
            first
                .commands
                .send(Command::RestartRegion { seconds: 30 })
                .await?;
            for (who, avatar) in [("the sender", &mut first), ("the other", &mut second)] {
                let notice = wait_on(&mut avatar.events, |event| match event {
                    Event::RegionRestart(notice) => Some(notice.clone()),
                    _ => None,
                })
                .await?;
                let sl_client_tokio::RegionRestartNotice::Scheduled {
                    seconds,
                    region_name,
                } = notice
                else {
                    return Err(format!("{imitates:?}: {who} read a cancellation").into());
                };
                assert_eq!(seconds, 30, "{imitates:?}: {who}");
                assert_eq!(
                    region_name.is_some(),
                    imitates == ImitatedGrid::SecondLife,
                    "{imitates:?}: {who}: only Second Life's notice names the region"
                );
            }
        }
        Ok(())
    }

    /// A change to the allowed agents is answered with the allowed **and** the
    /// banned agents, as OpenSim answers it; the `EstateAccess` capability then
    /// reads the change back to the manager, and Second Life's four empty
    /// lists to a resident.
    #[tokio::test]
    async fn estate_access_answers_as_the_grids_do() -> Result<(), TestError> {
        let grid = two_avatar_grid_imitating(ImitatedGrid::SecondLife).await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;
        let second_id = second.agent.agent_id();
        first
            .commands
            .send(Command::UpdateEstateAccess {
                delta: sl_client_tokio::EstateAccessDelta::BannedAgentAdd,
                target: sl_client_tokio::OwnerKey::Agent(second_id),
            })
            .await?;
        let mut kinds = Vec::new();
        while kinds.len() < 2 {
            let (kind, members) = wait_on(&mut first.events, |event| match event {
                Event::EstateAccessList { kind, members, .. } => Some((*kind, members.clone())),
                _ => None,
            })
            .await?;
            if kind == sl_client_tokio::EstateAccessKind::BannedAgents {
                assert_eq!(members, vec![second_id.uuid()]);
            }
            kinds.push(kind);
        }
        assert_eq!(
            kinds,
            vec![
                sl_client_tokio::EstateAccessKind::AllowedAgents,
                sl_client_tokio::EstateAccessKind::BannedAgents,
            ]
        );
        first
            .commands
            .send(Command::RequestEstateAccessLists)
            .await?;
        let lists = wait_on(&mut first.events, |event| match event {
            Event::EstateAccessLists(lists) => Some(lists.clone()),
            _ => None,
        })
        .await?;
        assert_eq!(
            lists
                .banned_agents
                .iter()
                .map(|ban| ban.agent)
                .collect::<Vec<_>>(),
            vec![second_id]
        );
        second
            .commands
            .send(Command::RequestEstateAccessLists)
            .await?;
        let lists = wait_on(&mut second.events, |event| match event {
            Event::EstateAccessLists(lists) => Some(lists.clone()),
            _ => None,
        })
        .await?;
        assert_eq!(*lists, sl_client_tokio::EstateAccessLists::default());
        Ok(())
    }

    /// An estate ban of two avatars takes one off the allowed list as it bans
    /// it, and is answered with the lists once, holding both.
    #[tokio::test]
    async fn an_estate_ban_bans_and_disallows_in_one_change() -> Result<(), TestError> {
        let grid = two_avatar_grid_imitating(ImitatedGrid::SecondLife).await?;
        let mut first = join(&grid, "First").await?;
        let allowed = sl_client_tokio::AgentKey::from(uuid::Uuid::from_u128(0xA110));
        let other = sl_client_tokio::AgentKey::from(uuid::Uuid::from_u128(0x07E2));
        first
            .commands
            .send(Command::UpdateEstateAccess {
                delta: sl_client_tokio::EstateAccessDelta::AllowedAgentAdd,
                target: sl_client_tokio::OwnerKey::Agent(allowed),
            })
            .await?;
        first
            .commands
            .send(Command::BanFromEstate {
                targets: vec![allowed, other],
                scope: sl_client_tokio::EstateAccessScope::AllEstates,
            })
            .await?;
        let mut answers = Vec::new();
        while answers.len() < 4 {
            answers.push(
                wait_on(&mut first.events, |event| match event {
                    Event::EstateAccessList { kind, members, .. } => Some((*kind, members.clone())),
                    _ => None,
                })
                .await?,
            );
        }
        assert_eq!(
            answers,
            vec![
                (
                    sl_client_tokio::EstateAccessKind::AllowedAgents,
                    vec![allowed.uuid()]
                ),
                (sl_client_tokio::EstateAccessKind::BannedAgents, Vec::new()),
                (sl_client_tokio::EstateAccessKind::AllowedAgents, Vec::new()),
                (
                    sl_client_tokio::EstateAccessKind::BannedAgents,
                    vec![allowed.uuid(), other.uuid()]
                ),
            ]
        );
        Ok(())
    }

    /// What an avatar is told when it asks for god powers: a grant at its
    /// level, an agent alert, or a keyed alert.
    async fn ask_for_god_powers(avatar: &mut Joined, godlike: bool) -> Result<String, TestError> {
        avatar
            .commands
            .send(Command::RequestGodlikePowers { godlike })
            .await?;
        wait_on(&mut avatar.events, |event| match event {
            Event::GodlikePowersGranted { god_level } => Some(format!("granted {god_level}")),
            Event::AgentAlertMessage { message, .. } if message.contains("god powers") => {
                Some(format!("agent alert {message}"))
            }
            Event::AlertMessage { alert_info, .. } => alert_info
                .first()
                .map(|info| format!("keyed alert {}", info.message)),
            _ => None,
        })
        .await
    }

    /// A request for god powers is answered as each grid answers it
    /// (`god-tools`, 2026-10-18): OpenSim grants a god account its level and
    /// the estate owner 220 and tells a resident it was denied; Second Life
    /// refuses everybody in a keyed alert.
    #[tokio::test]
    async fn god_powers_are_granted_as_each_grid_grants_them() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::OpenSim, ImitatedGrid::SecondLife] {
            let grid = FakeGridBuilder::new()
                .account(AccountConfig::new("First", "User", "password").estate_manager())
                .account(AccountConfig::new("Second", "User", "password"))
                .account(AccountConfig::new("Third", "User", "password").god_level(250))
                .imitates(imitates)
                .event_queue_hold(Duration::from_secs(2))
                .region(RegionConfig::default())
                .start()
                .await?;
            let mut owner = join(&grid, "First").await?;
            let mut resident = join(&grid, "Second").await?;
            let mut god = join(&grid, "Third").await?;
            let told = (
                ask_for_god_powers(&mut owner, true).await?,
                ask_for_god_powers(&mut resident, true).await?,
                ask_for_god_powers(&mut god, true).await?,
            );
            match imitates {
                ImitatedGrid::OpenSim => {
                    assert_eq!(
                        told,
                        (
                            "granted 220".to_owned(),
                            "agent alert /Request for god powers denied".to_owned(),
                            "granted 250".to_owned(),
                        )
                    );
                    assert_eq!(ask_for_god_powers(&mut god, false).await?, "granted 0");
                }
                ImitatedGrid::SecondLife => {
                    let refused = "keyed alert SpecialPowersRequestFailedLogged".to_owned();
                    assert_eq!(told, (refused.clone(), refused.clone(), refused));
                }
            }
        }
        Ok(())
    }

    /// Takes a freshly rezzed cube into `avatar`'s Objects folder and returns
    /// the inventory item the simulator minted — a donor a task-inventory
    /// write can drop into something else.
    async fn take_a_donor_item(
        avatar: &mut Joined,
        position: &Vector,
    ) -> Result<sl_client_tokio::InventoryItem, TestError> {
        let donor = rez_cube(avatar, position).await?;
        let objects_folder = avatar
            .agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_client_tokio::FolderType::Object.to_code()
                    })
                    .map(|folder| folder.folder_id)
            })
            .await
            .ok_or("the seeded account has no Objects folder")?;
        avatar
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    avatar.circuit,
                    donor.local_id,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(
                    objects_folder,
                ),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x0D02)),
                group_id: None,
            })
            .await?;
        wait_for_taken_item(&mut avatar.events).await
    }

    /// The `UpdateTaskInventory` payload that drops `item` into a prim. The
    /// simulator resolves the item by id from the agent's own inventory, so the
    /// masks and CRC carried here are along for the ride.
    fn task_item(item: &sl_client_tokio::InventoryItem) -> sl_client_tokio::RestoreItem {
        sl_client_tokio::RestoreItem {
            item_id: item.item_id,
            folder_id: item.folder_id,
            creator_id: item.creator_id,
            owner: item.owner,
            group: item.group,
            permissions: item.permissions,
            transaction_id: uuid::Uuid::from_u128(0x0D03),
            asset_type: item.item_type,
            inv_type: item.inv_type,
            flags: item.flags,
            sale_type: sl_client_tokio::SaleType::from_code(item.sale_type),
            sale_price: item.sale_price.clone(),
            name: item.name.clone(),
            description: item.description.clone(),
            creation_date: item.creation_date,
            crc: 0,
        }
    }

    /// Two residents with the same prim selected: one writes into its task
    /// inventory and the other is told, unasked, by the contents serial on the
    /// properties record — and stops being told the moment it deselects.
    ///
    /// This is the collision that has no arbitration behind it. Second Life has
    /// no edit lock: selection is a subscription, both residents may hold the
    /// prim indefinitely, and the loser of a race is simply the one who wrote
    /// second. What makes that survivable is that the loser is *told* — the
    /// contents serial is a prim's whole freshness marker, it travels in the
    /// properties record rather than in an `ObjectUpdate`, and a viewer that
    /// never receives it keeps a listing the region no longer holds and cannot
    /// tell the difference.
    #[tokio::test]
    async fn a_prims_contents_change_reaches_the_other_selector() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;

        let container = rez_cube(
            &mut first,
            &Vector {
                x: 141.0,
                y: 129.0,
                z: 26.0,
            },
        )
        .await?;
        // The region told the second avatar about the rez; it can select what
        // it was shown.
        let seen = wait_on(&mut second.events, |event| match event {
            Event::ObjectAdded(object) if object.full_id == container.full_id => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;

        // Both look. A fresh prim holds nothing, so both read serial zero.
        let mine = select(&mut first, container.local_id, container.full_id).await?;
        let theirs = select(&mut second, seen.local_id, container.full_id).await?;
        assert_eq!(
            mine.inventory_serial, 0,
            "a freshly rezzed prim reported a non-zero contents serial"
        );
        assert_eq!(
            theirs.inventory_serial, mine.inventory_serial,
            "the two selectors were answered different contents serials"
        );

        // One of them writes.
        let donor = take_a_donor_item(
            &mut first,
            &Vector {
                x: 143.0,
                y: 129.0,
                z: 26.0,
            },
        )
        .await?;
        first
            .commands
            .send(Command::UpdateTaskInventory {
                target: sl_client_tokio::ScopedObjectId::new(first.circuit, container.local_id),
                key: sl_client_tokio::TaskInventoryKey::Item,
                item: Box::new(task_item(&donor)),
            })
            .await?;

        // The writer is told in the same breath as the mutation...
        let written = properties_of(&mut first, container.full_id).await?;
        assert!(
            written.inventory_serial > mine.inventory_serial,
            "the writer's own contents serial did not advance ({} then {})",
            mine.inventory_serial,
            written.inventory_serial
        );
        // ...and the other resident, who asked for nothing, by the region.
        let told = properties_of(&mut second, container.full_id).await?;
        assert_eq!(
            told.inventory_serial, written.inventory_serial,
            "the other selector was not told the prim's contents changed"
        );

        // A read from either now returns the surviving record, which is the
        // whole of what "converged" means when nothing arbitrates.
        let reread = select(&mut second, seen.local_id, container.full_id).await?;
        assert_eq!(
            reread.inventory_serial, written.inventory_serial,
            "a re-read returned a serial neither write left behind"
        );

        // Deselecting ends the subscription: a resident who has stopped looking
        // is not sent the next change, exactly as a simulator stops sending it.
        second
            .commands
            .send(Command::DeselectObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    second.circuit,
                    seen.local_id,
                )],
            })
            .await?;
        first
            .commands
            .send(Command::UpdateTaskInventory {
                target: sl_client_tokio::ScopedObjectId::new(first.circuit, container.local_id),
                key: sl_client_tokio::TaskInventoryKey::Item,
                item: Box::new(task_item(&donor)),
            })
            .await?;
        let again = properties_of(&mut first, container.full_id).await?;
        assert!(
            again.inventory_serial > written.inventory_serial,
            "the second write did not advance the contents serial"
        );
        expect_no_properties(&mut second, container.full_id).await?;
        Ok(())
    }

    /// Two residents standing on the same parcel: one saves About Land and the
    /// other is sent the whole record unasked — and a save built from that push
    /// carries the first resident's change forward, where a save built from the
    /// record read at open silently reverts it.
    ///
    /// The revert is the sharp end of the whole task.
    /// `ParcelPropertiesUpdate` carries the *entire* record, not the field that
    /// changed, so a floater populated once and never re-read asserts every
    /// other field as it stood minutes ago. No grid stops it — there is nothing
    /// on the grid side that could tell a re-asserted field from an unchanged
    /// one — which makes converging the viewer's job and the unsolicited push
    /// the only material it has to do it with.
    #[tokio::test]
    async fn an_about_land_save_reaches_the_parcels_other_occupant() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;

        // What each avatar's About Land floater would have been seeded from:
        // the parcel it was pushed on arrival.
        let opened_first = next_parcel(&mut first).await?;
        let opened_second = next_parcel(&mut second).await?;
        assert_eq!(
            opened_second.local_id, opened_first.local_id,
            "the two avatars did not arrive on the same parcel"
        );

        // The first resident renames the parcel.
        let mut renamed = opened_first.to_update();
        renamed.name = "First's Land".to_owned();
        first
            .commands
            .send(Command::UpdateParcel(Box::new(renamed)))
            .await?;
        let echoed = next_parcel(&mut first).await?;
        assert_eq!(echoed.name, "First's Land");

        // The second resident, who asked for nothing, is sent the whole record
        // under the sequence id of an unsolicited push.
        let pushed = next_parcel(&mut second).await?;
        assert_eq!(
            pushed.name, "First's Land",
            "the parcel's other occupant was not told about the About Land save"
        );
        assert_eq!(
            pushed.sequence_id, 0,
            "a pushed parcel record carried a request's sequence id"
        );

        // The hazard, staged: a save built from the record the second resident
        // read at open re-asserts the old name and undoes the rename.
        let mut stale = opened_second.to_update();
        stale.description = "Second's description".to_owned();
        second
            .commands
            .send(Command::UpdateParcel(Box::new(stale)))
            .await?;
        let reverted = next_parcel(&mut second).await?;
        assert_eq!(
            reverted.description, "Second's description",
            "the second resident's own edit did not take"
        );
        assert_eq!(
            reverted.name, opened_second.name,
            "a save from a stale record was expected to revert the rename"
        );

        // And the property that matters: a save built from the *pushed* record
        // changes the one field the resident touched and leaves the other
        // resident's change standing.
        let restored = next_parcel(&mut first).await?;
        let mut converged = restored.to_update();
        converged.name = "First's Land".to_owned();
        first
            .commands
            .send(Command::UpdateParcel(Box::new(converged)))
            .await?;
        let settled = next_parcel(&mut first).await?;
        assert_eq!(settled.name, "First's Land");
        assert_eq!(
            settled.description, "Second's description",
            "a save from the pushed record reverted a field it never touched"
        );
        Ok(())
    }

    /// An About Land save on an OpenSim-flavoured grid goes over the
    /// `ParcelPropertiesUpdate` capability and keeps the parcel's media type,
    /// and the region's echo of it carries the sequence id of the client's last
    /// parcel request, as OpenSim's does.
    ///
    /// The teeth are the flavour's: an edit over the UDP message empties the
    /// media type there, as live OpenSim nulls it (and then refuses every later
    /// database commit of the region). A client that fell back to UDP where the
    /// capability is granted fails the media assertion.
    #[tokio::test]
    async fn an_about_land_save_keeps_the_media_type_on_opensim() -> Result<(), TestError> {
        const SEQUENCE_ID: i32 = 77;
        let mut running =
            start_configured(vec![RegionConfig::default()], None, ImitatedGrid::OpenSim).await?;
        running
            .commands
            .send(Command::RequestParcelProperties {
                west: 124.0,
                south: 124.0,
                east: 128.0,
                north: 128.0,
                sequence_id: SEQUENCE_ID,
                snap_selection: false,
            })
            .await?;
        let mut opened = None;
        running
            .wait_until("the parcel at the region centre", |event| match event {
                Event::ParcelProperties(parcel) if parcel.sequence_id == SEQUENCE_ID => {
                    opened = Some((**parcel).clone());
                    true
                }
                _ => false,
            })
            .await?;
        let opened = opened.ok_or("the parcel reply was not kept")?;
        let media_type =
            |parcel: &sl_client_tokio::ParcelInfo| parcel.media_data.clone().map(|m| m.media_type);
        assert_eq!(
            media_type(&opened),
            Some("none/none".to_owned()),
            "the OpenSim flavour did not send the media block OpenSim sends"
        );
        assert_eq!(
            opened.obscure_moap, None,
            "the OpenSim flavour sent the extended flags OpenSim does not"
        );

        let mut renamed = opened.to_update();
        renamed.name = "Renamed".to_owned();
        running
            .commands
            .send(Command::UpdateParcel(Box::new(renamed)))
            .await?;
        let mut echoed = None;
        running
            .wait_until("the echo of the save", |event| match event {
                Event::ParcelProperties(parcel) if parcel.name == "Renamed" => {
                    echoed = Some((**parcel).clone());
                    true
                }
                _ => false,
            })
            .await?;
        let echoed = echoed.ok_or("the echo was not kept")?;
        assert_eq!(
            media_type(&echoed),
            Some("none/none".to_owned()),
            "the save lost the media type: it went out over UDP"
        );
        assert_eq!(
            echoed.sequence_id, SEQUENCE_ID,
            "the echo did not carry the last request's sequence id"
        );
        Ok(())
    }

    /// The next parcel record `avatar` is sent, however it was prompted.
    async fn next_parcel(avatar: &mut Joined) -> Result<sl_client_tokio::ParcelInfo, TestError> {
        wait_on(&mut avatar.events, |event| match event {
            Event::ParcelProperties(parcel) => Some((**parcel).clone()),
            _ => None,
        })
        .await
    }

    /// An estate manager saves the Region tab and every avatar in the region is
    /// sent the new `RegionInfo`, not only the one who saved it.
    ///
    /// A region's configuration has no subscription to belong to — every avatar
    /// in the region is standing in it — so this is the one push of the three
    /// that goes to everybody.
    #[tokio::test]
    async fn a_region_info_save_reaches_the_regions_other_avatar() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;

        second.commands.send(Command::RequestRegionInfo).await?;
        let before = next_region_limits(&mut second).await?;
        let raised = before.max_agents.saturating_add(7);

        // The save re-asserts the whole tab, so the two fields this case does
        // not touch are carried over from what it just read -- the same shape
        // as the About Land form, and the same hazard if they were not.
        let update = sl_client_tokio::RegionInfoUpdate {
            agent_limit: i32::try_from(raised)?,
            object_bonus: before.object_bonus_factor,
            maturity: before.maturity,
            ..sl_client_tokio::RegionInfoUpdate::default()
        };
        first.commands.send(Command::SetRegionInfo(update)).await?;

        let saved = next_region_limits(&mut first).await?;
        assert_eq!(
            saved.max_agents, raised,
            "the estate manager's own region save did not take"
        );
        let told = next_region_limits(&mut second).await?;
        assert_eq!(
            told.max_agents, raised,
            "the region's other avatar was not told its configuration changed"
        );
        Ok(())
    }

    /// The Region tab's save takes each grid's road and keeps what that road
    /// can carry (`region-info`, 2026-10-17): Second Life grants
    /// `DispatchRegionInfo`, which carries the fly-over and search settings;
    /// OpenSim grants none, and the UDP `setregioninfo` has no room for them.
    /// Either way the region's record comes back without the extended block on
    /// OpenSim and with it on Second Life.
    #[tokio::test]
    async fn a_region_save_keeps_what_each_grids_road_carries() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatar_grid_imitating(imitates).await?;
            let mut first = join(&grid, "First").await?;
            first.commands.send(Command::RequestRegionInfo).await?;
            let before = next_region_limits(&mut first).await?;
            let update = sl_client_tokio::RegionInfoUpdate {
                agent_limit: i32::try_from(before.max_agents)?,
                object_bonus: before.object_bonus_factor,
                maturity: before.maturity,
                block_fly_over: true,
                block_parcel_search: true,
                ..sl_client_tokio::RegionInfoUpdate::default()
            };
            first.commands.send(Command::SetRegionInfo(update)).await?;
            let saved = next_region_limits(&mut first).await?;
            let second_life = imitates == ImitatedGrid::SecondLife;
            for flag in [
                sl_client_tokio::RegionFlags::BLOCK_FLYOVER,
                sl_client_tokio::RegionFlags::BLOCK_PARCEL_SEARCH,
            ] {
                assert_eq!(
                    saved.flags().contains(flag),
                    second_life,
                    "{imitates:?}: the save's {flag:?} came back wrong"
                );
            }
            assert_eq!(
                saved.region_flags_extended.is_some(),
                second_life,
                "{imitates:?}: the record's extended flags block"
            );
        }
        Ok(())
    }

    /// A Debug-tab save is told by `SimStats` alone — both avatars' next
    /// statistics carry the new flags, and no `RegionInfo` comes before them
    /// (`region-info`, 2026-10-17, OpenSim; Second Life unmeasured and
    /// imitated alike).
    #[tokio::test]
    async fn a_debug_save_is_told_by_sim_stats_alone() -> Result<(), TestError> {
        for imitates in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let grid = two_avatar_grid_imitating(imitates).await?;
            let mut first = join(&grid, "First").await?;
            let mut second = join(&grid, "Second").await?;
            first
                .commands
                .send(Command::SetRegionDebug(
                    sl_client_tokio::RegionDebugUpdate {
                        disable_scripts: true,
                        ..sl_client_tokio::RegionDebugUpdate::default()
                    },
                ))
                .await?;
            for (who, avatar) in [("the manager", &mut first), ("the other", &mut second)] {
                let told = wait_on(&mut avatar.events, |event| match event {
                    Event::RegionLimits(_) => Some(Err(())),
                    Event::SimStats(stats)
                        if stats
                            .flags()
                            .contains(sl_client_tokio::RegionFlags::SKIP_SCRIPTS) =>
                    {
                        Some(Ok(()))
                    }
                    _ => None,
                })
                .await?;
                assert!(
                    told.is_ok(),
                    "{imitates:?}: {who} was sent a RegionInfo for a Debug-tab save"
                );
            }
        }
        Ok(())
    }

    /// The restart schedule over Second Life's `RegionSchedule`: none to
    /// start with, an estate manager's write read back, and a resident's
    /// write refused without touching it.
    #[tokio::test]
    async fn the_restart_schedule_round_trips_for_a_manager_only() -> Result<(), TestError> {
        let grid = two_avatar_grid_imitating(ImitatedGrid::SecondLife).await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;
        let schedule_of = |event: &Event| match event {
            Event::RegionSchedule(schedule) => Some(*schedule),
            _ => None,
        };
        first.commands.send(Command::RequestRegionSchedule).await?;
        assert_eq!(wait_on(&mut first.events, schedule_of).await?, None);
        let weekly = sl_client_tokio::RegionSchedule {
            when: sl_client_tokio::RestartWhen::Weekly(sl_client_tokio::RestartDays::from_letters(
                "TR",
            )),
            seconds_after_midnight: 7200,
        };
        first
            .commands
            .send(Command::SetRegionSchedule {
                schedule: Some(weekly),
            })
            .await?;
        assert_eq!(wait_on(&mut first.events, schedule_of).await?, Some(weekly));
        second
            .commands
            .send(Command::SetRegionSchedule { schedule: None })
            .await?;
        second.commands.send(Command::RequestRegionSchedule).await?;
        assert_eq!(
            wait_on(&mut second.events, schedule_of).await?,
            Some(weekly),
            "a resident's write changed the schedule"
        );
        Ok(())
    }

    /// The PBR terrain overrides over Second Life's `ModifyRegion`: four
    /// `undef` overrides to start with, as aditi states them; a resident's
    /// write refused with the grid's reason, and nothing changed; an estate
    /// manager's taken and read back.
    #[tokio::test]
    async fn the_terrain_overrides_round_trip_for_a_manager_only() -> Result<(), TestError> {
        let grid = two_avatar_grid_imitating(ImitatedGrid::SecondLife).await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;
        let read_of = |event: &Event| match event {
            Event::TerrainMaterialOverrides(answer) => Some(answer.as_ref().clone()),
            _ => None,
        };
        let written_of = |event: &Event| match event {
            Event::TerrainMaterialOverridesWritten(answer) => Some(answer.as_ref().clone()),
            _ => None,
        };
        first
            .commands
            .send(Command::RequestTerrainMaterialOverrides)
            .await?;
        let none = sl_client_tokio::TerrainMaterialOverrides(core::array::from_fn(|_slot| {
            sl_client_tokio::Llsd::Undef
        }));
        let read = wait_on(&mut first.events, read_of).await?;
        assert!(read.success, "the read failed: {read:?}");
        assert_eq!(read.overrides, Some(none.clone()));

        let mut transformed = sl_client_tokio::TerrainMaterialOverrides::default();
        if let Some(slot) = transformed.0.first_mut() {
            *slot = sl_client_tokio::Llsd::Map(std::collections::HashMap::from([(
                "ti".to_owned(),
                sl_client_tokio::Llsd::Array(vec![sl_client_tokio::Llsd::Map(
                    std::collections::HashMap::from([(
                        "r".to_owned(),
                        sl_client_tokio::Llsd::Real(0.5),
                    )]),
                )]),
            )]));
        }
        second
            .commands
            .send(Command::SetTerrainMaterialOverrides(Box::new(
                transformed.clone(),
            )))
            .await?;
        let refused = wait_on(&mut second.events, written_of).await?;
        assert!(!refused.success, "a resident's write was taken");
        assert!(
            refused
                .message
                .as_deref()
                .is_some_and(|message| message.ends_with("Not an estate owner or estate manager")),
            "the refusal says why: {refused:?}"
        );
        second
            .commands
            .send(Command::RequestTerrainMaterialOverrides)
            .await?;
        assert_eq!(
            wait_on(&mut second.events, read_of).await?.overrides,
            Some(none),
            "a resident's write changed the overrides"
        );

        first
            .commands
            .send(Command::SetTerrainMaterialOverrides(Box::new(
                transformed.clone(),
            )))
            .await?;
        assert!(wait_on(&mut first.events, written_of).await?.success);
        first
            .commands
            .send(Command::RequestTerrainMaterialOverrides)
            .await?;
        assert_eq!(
            wait_on(&mut first.events, read_of).await?.overrides,
            Some(transformed)
        );
        Ok(())
    }

    /// The next region-limits record `avatar` is sent, however it was prompted.
    async fn next_region_limits(
        avatar: &mut Joined,
    ) -> Result<sl_client_tokio::RegionLimits, TestError> {
        wait_on(&mut avatar.events, |event| match event {
            Event::RegionLimits(limits) => Some(limits.clone()),
            _ => None,
        })
        .await
    }

    /// An estate manager applies new ground textures and every avatar in the
    /// region is re-handshaked, not only the one who applied them.
    ///
    /// The commit is the only estate command whose whole purpose is that
    /// *everybody* sees it — a `RegionHandshake` is the one message a terrain
    /// composition travels in, and a viewer that never receives it keeps
    /// drawing the ground it arrived on. The handshake is stamped with the
    /// receiving session's own identity, so what the region publishes is the
    /// composition and each watcher builds its own message.
    #[tokio::test]
    async fn a_terrain_texture_commit_reaches_the_regions_other_avatar() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut first = join(&grid, "First").await?;
        let mut second = join(&grid, "Second").await?;

        let ground = uuid::Uuid::from_u128(0xF0_0DBEEF);
        let terrain = sl_client_tokio::RegionTerrainUpdate {
            detail_textures: [ground; 4],
            ..sl_client_tokio::RegionTerrainUpdate::default()
        };
        first
            .commands
            .send(Command::SetRegionTerrain(terrain))
            .await?;

        for (name, avatar) in [
            ("the estate manager", &mut first),
            ("the bystander", &mut second),
        ] {
            let handshake = wait_on(&mut avatar.events, |event| match event {
                Event::RegionInfoHandshake(identity)
                    if identity.terrain.detail_textures[0] == ground =>
                {
                    Some((**identity).clone())
                }
                _ => None,
            })
            .await;
            assert!(
                handshake.is_ok(),
                "{name} was never re-handshaked after the terrain commit"
            );
        }
        Ok(())
    }

    /// A **linkset** survives a take and comes back whole.
    ///
    /// Two things are being asserted, and neither holds by accident. A take
    /// names only the root — that is what a viewer selects — so the child has
    /// to be gathered on the grid side or it stays behind in the region with a
    /// parent nothing holds any more. And what comes back is rebuilt out of the
    /// asset text: the region mints four fresh ids (two local, two keys), reads
    /// the root's placement from `pos` and the child's from `childpos`, and
    /// re-parents the child to the root's *new* local id. A child rezzed at its
    /// stored offset but parented to nothing would stand a metre from the root
    /// instead of on it, and the region would still look right in the log.
    #[tokio::test]
    async fn a_taken_linkset_rezzes_back_whole() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut avatar = join(&grid, "First").await?;

        let base = Vector {
            x: 140.0,
            y: 130.0,
            z: 26.0,
        };
        let above = Vector {
            z: base.z + 1.0,
            ..base.clone()
        };
        let root = rez_cube(&mut avatar, &base).await?;
        let child = rez_cube(&mut avatar, &above).await?;
        avatar
            .commands
            .send(Command::LinkObjects {
                local_ids: vec![
                    sl_client_tokio::ScopedObjectId::new(avatar.circuit, root.local_id),
                    sl_client_tokio::ScopedObjectId::new(avatar.circuit, child.local_id),
                ],
            })
            .await?;
        // The child re-sent with the root's local id as its `ParentID`: the
        // link took, and its position is now the offset a take will serialise.
        let child_key = child.full_id;
        let root_local_id = root.local_id;
        let linked = wait_on(&mut avatar.events, |event| match event {
            Event::ObjectUpdated(object)
                if object.full_id == child_key && object.parent_id == root_local_id =>
            {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;

        let objects_folder = avatar
            .agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_client_tokio::FolderType::Object.to_code()
                    })
                    .map(|folder| folder.folder_id)
            })
            .await
            .ok_or("the seeded account has no Objects folder")?;
        // The take names the root alone, exactly as a viewer's selection does.
        avatar
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    avatar.circuit,
                    root.local_id,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(
                    objects_folder,
                ),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x11E5)),
                group_id: None,
            })
            .await?;
        // The filed item and both kills in **one** pass, because their order is
        // the grid's and not this test's to assume. The kills go out over UDP
        // straight away; a Second-Life-flavoured take's item rides the event
        // queue and lands on the next long-poll, so it arrives *after* them.
        // Draining for the item first is how this test hung once the flavour
        // started deciding the announcement — the wait for the item ate both
        // kills on its way past, and the wait for the kills then never ended.
        let mut standing: Vec<_> = [root.local_id, child.local_id]
            .into_iter()
            .map(|local_id| sl_client_tokio::ScopedObjectId::new(avatar.circuit, local_id))
            .collect();
        let mut taken = None;
        let deadline = whole_wait();
        while taken.is_none() || !standing.is_empty() {
            let event = tokio::time::timeout_at(deadline, avatar.events.recv())
                .await?
                .ok_or("client event stream ended early")?;
            match event {
                Event::InventoryItemCreated { item, .. }
                    if i32::from(item.item_type) == sl_proto::AssetType::Object.to_code() =>
                {
                    taken = Some(item);
                }
                Event::InventoryBulkUpdate { items, .. } => {
                    taken = items
                        .into_iter()
                        .find(|item| {
                            i32::from(item.item_type) == sl_proto::AssetType::Object.to_code()
                        })
                        .or(taken);
                }
                Event::ObjectRemoved { local_id, .. } => {
                    standing.retain(|waiting| *waiting != local_id);
                }
                _other => {}
            }
        }
        let item = taken.ok_or("the take filed no object item")?;

        let landing = Vector {
            x: 150.0,
            y: 150.0,
            z: 30.0,
        };
        avatar
            .commands
            .send(Command::RezObjectFromInventory {
                params: Box::new(rez_params(&item, &landing)),
            })
            .await?;
        let mut rezzed = Vec::new();
        while rezzed.len() < 2 {
            let object = wait_on(&mut avatar.events, |event| match event {
                Event::ObjectAdded(object) => Some((**object).clone()),
                _ => None,
            })
            .await?;
            rezzed.push(object);
        }
        let (rezzed_root, rezzed_child) = match rezzed.as_slice() {
            [first, second] if first.parent_id == sl_client_tokio::RegionLocalObjectId(0) => {
                (first, second)
            }
            [first, second] => (second, first),
            _unreachable => return Err("the rez streamed something other than two objects".into()),
        };
        assert_eq!(
            rezzed_child.parent_id, rezzed_root.local_id,
            "the rezzed child was not parented to the rezzed root"
        );
        assert_ne!(
            rezzed_root.full_id, root.full_id,
            "the rez reused the taken object's key instead of minting one"
        );
        assert_eq!(
            rezzed_root.motion.position, landing,
            "the root did not land where the ray ended"
        );
        assert_eq!(
            rezzed_child.motion.position, linked.motion.position,
            "the child came back at something other than its offset from the root"
        );
        assert_eq!(rezzed_root.scale, root.scale);
        assert_eq!(rezzed_child.scale, child.scale);
        Ok(())
    }

    /// **A take tells a viewer nothing about where the object lives**, and the
    /// rez works anyway.
    ///
    /// This is the fake grid imitating Second Life, which is what it does unless
    /// asked otherwise ([`sl_fake_grid::ObjectAssetPolicy`]). Measured on aditi
    /// 2026-09-06: eleven of eleven object inventory items answered with a nil
    /// `asset_id`, in the AIS3 listing and in the per-item fetch, every one of
    /// them full-perm to its owner — so the withholding is about the class, not
    /// about permissions, and no viewer can open an object asset there at all.
    ///
    /// The second half is the half that is easy to get wrong. Withholding the id
    /// must not cost the resident the object: on Second Life a taken object
    /// drags back out of inventory like any other, because the *simulator*
    /// resolves the body and the viewer never needed it. A fake grid that
    /// withheld the id by simply not writing the body would pass the first
    /// assertion here and fail a resident.
    #[tokio::test]
    async fn a_take_withholds_the_object_asset_and_the_rez_still_works() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut avatar = join(&grid, "First").await?;

        let item = take_a_donor_item(
            &mut avatar,
            &Vector {
                x: 143.0,
                y: 137.0,
                z: 26.0,
            },
        )
        .await?;
        assert!(
            item.asset_id.is_nil(),
            "the take named an asset ({}); Second Life names none",
            item.asset_id
        );

        let landing = Vector {
            x: 144.0,
            y: 138.0,
            z: 28.0,
        };
        avatar
            .commands
            .send(Command::RezObjectFromInventory {
                params: Box::new(rez_params(&item, &landing)),
            })
            .await?;
        let rezzed = wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) if object.motion.position == landing => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;
        assert_eq!(
            rezzed.motion.position, landing,
            "an item with no asset id did not come back into the world"
        );
        Ok(())
    }

    /// **A take gives back the prim it took**, not the part of it the asset
    /// format can spell.
    ///
    /// This grid imitates Second Life by default, so the published object body
    /// is the Linden text form, and that format has no keyword for a face's
    /// glow, for `ExtraParams` (a light, a flexi path, a sculpt, a **mesh**),
    /// for floating text, media, a texture animation or a particle system —
    /// `sl_object_asset`'s `the_text_carries_none_of_the_modern_prim` is the
    /// record of it. A grid that rezzed out of those bytes would answer a
    /// resident who took a lamp with a plain white box.
    ///
    /// Neither live grid does: OpenSim's body is `SceneObjectSerializer` XML,
    /// which carries all of it (and which this grid writes under
    /// [`sl_fake_grid::ObjectAssetPolicy::Served`]), and Second Life's
    /// simulator has the object itself and reads no asset at all. So this one
    /// keeps the linkset a take removed and rezzes from that, whichever body
    /// it published.
    ///
    /// The catalogue's `light-box` is the fixture because it carries three of
    /// the missing things at once — a light, glow, and full-bright faces — so a
    /// rez that went back through the text fails on all three rather than
    /// looking merely dim.
    #[tokio::test]
    async fn a_taken_prim_comes_back_with_the_light_the_text_cannot_carry() -> Result<(), TestError>
    {
        let light_box = sl_fake_grid::fixtures::catalogue::entry("light-box")
            .ok_or("the catalogue has no light-box")?;
        // The catalogue's owner, since nobody else may take its prims.
        let grid = FakeGridBuilder::new()
            .account(
                AccountConfig::new("First", "User", "password")
                    .with_agent_id(sl_fake_grid::fixtures::catalogue::CATALOGUE_OWNER_ID),
            )
            .event_queue_hold(Duration::from_secs(2))
            .region(sl_fake_grid::catalogue().into_region(RegionConfig::default()))
            .start()
            .await?;
        let mut avatar = join(&grid, "First").await?;

        // What the region streamed, so "came back the same" is measured against
        // the prim that was actually standing there.
        let before = wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) | Event::ObjectUpdated(object)
                if object.full_id == light_box.full_id =>
            {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;
        let before_extra = sl_proto::decode_extra_params(&before.extra_params);
        assert!(
            before_extra.light.is_some(),
            "the catalogue's light-box has no light to lose"
        );

        let objects_folder = avatar
            .agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_client_tokio::FolderType::Object.to_code()
                    })
                    .map(|folder| folder.folder_id)
            })
            .await
            .ok_or("the seeded account has no Objects folder")?;
        avatar
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    avatar.circuit,
                    before.local_id,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(
                    objects_folder,
                ),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(
                    0x11_6B,
                )),
                group_id: None,
            })
            .await?;
        let item = wait_for_taken_item(&mut avatar.events).await?;

        let landing = Vector {
            x: 150.0,
            y: 150.0,
            z: 27.0,
        };
        avatar
            .commands
            .send(Command::RezObjectFromInventory {
                params: Box::new(rez_params(&item, &landing)),
            })
            .await?;
        let rezzed = wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) if object.motion.position == landing => {
                Some((**object).clone())
            }
            _ => None,
        })
        .await?;

        let extra = sl_proto::decode_extra_params(&rezzed.extra_params);
        assert_eq!(
            extra.light, before_extra.light,
            "the rezzed prim lost the light it was taken with"
        );
        let faces = sl_proto::decode_texture_entry(&rezzed.texture_entry, 6);
        let face = faces.face(0).ok_or("the rezzed prim has no first face")?;
        assert!(
            face.glow > 0.0,
            "the rezzed prim lost the glow it was taken with"
        );
        assert!(
            face.fullbright(),
            "the rezzed prim lost the full-bright bit it was taken with"
        );
        assert_eq!(
            rezzed.shape, before.shape,
            "the rezzed prim is not the shape that was taken"
        );
        // A fresh key, because the object rezzed is a new one: the asset names
        // the prim it was taken from, and something else may hold that id now.
        assert_ne!(rezzed.full_id, before.full_id);
        Ok(())
    }

    /// The other grid: a take **names** the object's asset, and it is fetchable
    /// and describes the object that was taken.
    ///
    /// OpenSim's side of the same divergence, asked for explicitly
    /// ([`sl_fake_grid::ObjectAssetPolicy::Served`]). Two things are asserted
    /// together because either alone would pass a grid that is broken in the
    /// other way: an id nothing serves is the failure the whole asset-id family
    /// exists to catch, and bytes that describe some *other* prim would be a
    /// take that filed the wrong object.
    ///
    /// The bytes are decoded as **OpenSim's** format, which is the third thing
    /// this asserts: `AssetType::Object` is `<SceneObjectGroup>` XML on that
    /// grid and the Linden text on the other, and a grid that named OpenSim
    /// while serving the text would serve bytes no OpenSim ever wrote.
    #[tokio::test]
    async fn an_opensim_flavoured_take_names_a_fetchable_object_asset() -> Result<(), TestError> {
        let grid = FakeGridBuilder::new()
            .account(AccountConfig::new("First", "User", "password"))
            .event_queue_hold(Duration::from_secs(2))
            .object_assets(sl_fake_grid::ObjectAssetPolicy::Served)
            .region(RegionConfig::default())
            .start()
            .await?;
        let mut avatar = join(&grid, "First").await?;

        let position = Vector {
            x: 147.0,
            y: 139.0,
            z: 26.0,
        };
        // The object's own key, kept from the rez: what the asset has to name
        // back if the take serialised the prim it was pointed at.
        let taken = rez_cube(&mut avatar, &position).await?;
        let objects_folder = avatar
            .agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .folders()
                    .find(|folder| {
                        folder.folder_type == sl_client_tokio::FolderType::Object.to_code()
                    })
                    .map(|folder| folder.folder_id)
            })
            .await
            .ok_or("the seeded account has no Objects folder")?;
        avatar
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    avatar.circuit,
                    taken.local_id,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(
                    objects_folder,
                ),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x0B1E)),
                group_id: None,
            })
            .await?;
        let item = wait_for_taken_item(&mut avatar.events).await?;
        assert!(
            !item.asset_id.is_nil(),
            "an OpenSim-flavoured take filed an item with no asset id"
        );

        avatar
            .commands
            .send(Command::FetchAsset {
                asset_id: sl_client_tokio::AssetKey::from(item.asset_id),
                asset_type: sl_proto::AssetType::Object,
                byte_range: None,
            })
            .await?;
        let fetched_id = item.asset_id;
        let bytes = wait_on(&mut avatar.events, |event| match event {
            Event::AssetReceived(fetched) if fetched.id == fetched_id => Some(fetched.data.clone()),
            _ => None,
        })
        .await?;
        let group = sl_object_asset::opensim::SceneObjectGroup::decode(&bytes)?;
        assert_eq!(
            group.root.uuid,
            taken.full_id.uuid(),
            "the asset names a different prim than the one taken"
        );
        assert_eq!(group.root.name, item.name);
        Ok(())
    }

    /// A **no-copy** item is consumed by the rez: the object goes into the
    /// world and the item is gone, and the client is told so.
    ///
    /// This is OpenSim's rule (`DoPostRezWhenFromItem`) and it is decided by the
    /// item's own owner mask, not by the `remove_item` flag the client sent —
    /// the flag is what the viewer *expected*, and a viewer that dragged out a
    /// no-copy object and kept the item would be showing a copy the grid does
    /// not have. Everything the fake grid mints is full-permission, so the copy
    /// bit is cleared on the grid side here to reach the arm at all.
    #[tokio::test]
    async fn rezzing_a_no_copy_item_consumes_it() -> Result<(), TestError> {
        let grid = two_avatar_grid().await?;
        let mut avatar = join(&grid, "First").await?;

        let item = take_a_donor_item(
            &mut avatar,
            &Vector {
                x: 145.0,
                y: 135.0,
                z: 26.0,
            },
        )
        .await?;
        let item_id = item.item_id;
        let stripped = avatar
            .agent
            .with_sim(|sim| {
                let mut held = sim.agent_inventory().item(item_id).cloned()?;
                held.permissions.owner =
                    held.permissions.owner & !sl_client_tokio::Permissions::COPY;
                sim.agent_inventory_mut().insert_item(held.clone());
                Some(held)
            })
            .await
            .ok_or("the take's item was not in the agent's inventory")?;

        avatar
            .commands
            .send(Command::RezObjectFromInventory {
                params: Box::new(rez_params(
                    &stripped,
                    &Vector {
                        x: 146.0,
                        y: 136.0,
                        z: 27.0,
                    },
                )),
            })
            .await?;
        // The object still rezzes -- consuming the item is what happens
        // *after* the rez, not instead of it.
        let rezzed = wait_on(&mut avatar.events, |event| match event {
            Event::ObjectAdded(object) => Some((**object).clone()),
            _ => None,
        })
        .await?;
        assert_eq!(
            rezzed.motion.position,
            Vector {
                x: 146.0,
                y: 136.0,
                z: 27.0
            }
        );
        let removed = wait_on(&mut avatar.events, |event| match event {
            Event::InventoryItemsRemoved { items } if items.contains(&item_id) => Some(()),
            _ => None,
        })
        .await;
        assert!(
            removed.is_ok(),
            "a no-copy item survived the rez that consumed it"
        );
        let still_held = avatar
            .agent
            .with_sim(|sim| sim.agent_inventory().item(item_id).is_some())
            .await;
        assert!(
            !still_held,
            "the grid kept a no-copy item it told the client it had removed"
        );
        Ok(())
    }

    /// The [`RezObjectParams`](sl_client_tokio::RezObjectParams) that rez `item`
    /// at `position`, as a viewer's drag-out builds them: the ray is bypassed so
    /// the object lands exactly there, and the masks and CRC are what the client
    /// believes about the item rather than anything the grid checks.
    fn rez_params(
        item: &sl_client_tokio::InventoryItem,
        position: &Vector,
    ) -> sl_client_tokio::RezObjectParams {
        sl_client_tokio::RezObjectParams {
            group_id: None,
            from_task_id: None,
            bypass_raycast: true,
            ray_start: position.clone(),
            ray_end: position.clone(),
            ray_target_id: None,
            ray_end_is_intersection: false,
            rez_selected: false,
            remove_item: false,
            item_flags: item.flags,
            group_mask: item.permissions.group,
            everyone_mask: item.permissions.everyone,
            next_owner_mask: item.permissions.next_owner,
            item: task_item(item),
        }
    }

    /// What a client learned of its region's script syntax on arrival.
    struct SyntaxArrival {
        /// The `SimulatorFeatures` reply.
        features: sl_proto::SimulatorFeatures,
        /// Whether the seed granted the `LSLSyntax` capability.
        granted: bool,
        /// The table the client decoded, or the reason it refused the
        /// document; [`None`] when it fetched nothing.
        document: Option<Result<sl_proto::LslSyntax, String>>,
    }

    /// Logs a client into a grid imitating `imitates`, its script syntax
    /// overridden by `policy`, and waits for what it learns of the syntax:
    /// the feature document, the capability map and — when `fetches` — the
    /// decoded document or the decode failure the client reports.
    async fn arrive_for_syntax(
        imitates: ImitatedGrid,
        policy: Option<sl_fake_grid::LslSyntaxPolicy>,
        fetches: bool,
    ) -> Result<SyntaxArrival, TestError> {
        let mut builder = FakeGridBuilder::new()
            .account(AccountConfig::new("Test", "User", "password"))
            .imitates(imitates)
            .region(RegionConfig::default())
            .event_queue_hold(Duration::from_secs(2));
        if let Some(policy) = policy {
            builder = builder.lsl_syntax(policy);
        }
        let grid = builder.start().await?;
        let mut client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request: LoginRequest::new(
                "Test",
                "User",
                "password",
                StartLocation::Last,
                "sl-fake-grid-e2e",
                "0.0",
            ),
        })
        .await?;
        client.set_diagnostics(true);
        let LiveSession {
            events: mut event_rx,
            commands: command_tx,
            diagnostics: mut diag_rx,
            capabilities: mut caps_rx,
            run,
            ..
        } = LiveSession::spawn(client);

        let caps = tokio::time::timeout(WAIT, caps_rx.wait_for(|map| !map.is_empty()))
            .await?
            .map_err(|_closed| "no capability map")?
            .clone();
        let mut features = None;
        let mut document = None;
        let deadline = whole_wait();
        while features.is_none() || (fetches && document.is_none()) {
            tokio::select! {
                event = tokio::time::timeout_at(deadline, event_rx.recv()) => {
                    match event?.ok_or("client event stream ended early")? {
                        Event::SimulatorFeatures(reply) => features = Some(*reply),
                        Event::LslSyntax(syntax) => document = Some(Ok(*syntax)),
                        _other => {}
                    }
                }
                diagnostic = tokio::time::timeout_at(deadline, diag_rx.recv()) => {
                    if let sl_proto::Diagnostic::CapsDecodeFailed { message, reason } =
                        diagnostic?.ok_or("the diagnostics stream ended early")?
                        && message == "LSLSyntax"
                    {
                        document = Some(Err(reason.unwrap_or_default()));
                    }
                }
            }
        }
        drop(command_tx);
        run.abort();
        Ok(SyntaxArrival {
            features: features.ok_or("no SimulatorFeatures")?,
            granted: caps.contains_key("LSLSyntax"),
            document,
        })
    }

    /// The table a viewer decodes from `document`.
    fn decoded(
        document: &sl_fake_grid::LslSyntaxDocument,
    ) -> Result<sl_proto::LslSyntax, TestError> {
        Ok(sl_wire::parse_lsl_syntax(&sl_wire::parse_llsd_xml(
            document.text(),
        )?)?)
    }

    /// **Each flavour advertises and serves its live grid's script syntax.** A
    /// Second-Life-flavoured region names Linden's document by the id and
    /// version aditi advertised for it, an OpenSim-flavoured one its
    /// `ScriptSyntax.xml` by the id on its first line and no version, and the
    /// client fetches each over `LSLSyntax` and decodes exactly the table the
    /// document holds — the `os*` functions on OpenSim's alone.
    #[tokio::test]
    async fn each_flavour_serves_its_grids_script_syntax() -> Result<(), TestError> {
        for (imitates, document) in [
            (
                ImitatedGrid::SecondLife,
                sl_fake_grid::LslSyntaxDocument::second_life(),
            ),
            (
                ImitatedGrid::OpenSim,
                sl_fake_grid::LslSyntaxDocument::open_sim(),
            ),
        ] {
            let arrival = arrive_for_syntax(imitates, None, true).await?;
            assert!(arrival.granted, "{imitates:?}");
            assert_eq!(arrival.features.lsl_syntax_id, Some(document.id()));
            assert_eq!(
                arrival.features.lsl_syntax_version.as_deref(),
                document.version()
            );
            let syntax = arrival
                .document
                .ok_or("no document")?
                .map_err(|reason| format!("{imitates:?}: refused: {reason}"))?;
            assert_eq!(
                syntax.function("osGetSimulatorVersion").is_some(),
                imitates == ImitatedGrid::OpenSim
            );
            assert_eq!(syntax, decoded(&document)?, "{imitates:?}");
        }
        Ok(())
    }

    /// A region with no syntax to serve advertises no id and grants no
    /// capability, and one serving a document at a schema version the client
    /// does not implement is refused by name while the session carries on.
    #[tokio::test]
    async fn a_region_without_a_usable_syntax_is_survived() -> Result<(), TestError> {
        let withheld = arrive_for_syntax(
            ImitatedGrid::OpenSim,
            Some(sl_fake_grid::LslSyntaxPolicy::Withhold),
            false,
        )
        .await?;
        assert!(!withheld.granted);
        assert_eq!(withheld.features.lsl_syntax_id, None);
        assert_eq!(withheld.features.lsl_syntax_version, None);

        let future = sl_fake_grid::LslSyntaxDocument::at_schema_version(3);
        let refused = arrive_for_syntax(
            ImitatedGrid::SecondLife,
            Some(sl_fake_grid::LslSyntaxPolicy::Serve(future.clone())),
            true,
        )
        .await?;
        assert_eq!(refused.features.lsl_syntax_id, Some(future.id()));
        assert_eq!(refused.features.lsl_syntax_version, None);
        let reason = refused
            .document
            .ok_or("no document")?
            .err()
            .ok_or("a version-3 document was accepted")?;
        assert!(reason.contains("version"), "{reason}");
        Ok(())
    }

    /// A region split down `x = 136` into West (1), where the login lands,
    /// and East (2); the estate allows parcel environments when
    /// `environments` says so, and East has one of its own, `east_sky`.
    fn two_parcels(
        environments: bool,
        east_sky: Option<sl_proto::EnvironmentSettings>,
    ) -> RegionConfig {
        use sl_proto::{AgentKey, OwnerKey, ParcelKey, RegionLocalParcelId};
        let owner = OwnerKey::Agent(AgentKey::from(uuid::Uuid::from_u128(0x0E)));
        let mut fixture = sl_fake_grid::RegionFixture::new();
        if environments {
            fixture.world.allow_parcel_environments();
        }
        for (id, name, west, east) in [(1, "West", 0.0, 136.0), (2, "East", 136.0, 256.0)] {
            fixture.world.add_parcel(
                sl_fake_grid::rect_parcel(
                    RegionLocalParcelId(id),
                    owner,
                    name,
                    west,
                    0.0,
                    east,
                    256.0,
                ),
                ParcelKey::from(uuid::Uuid::from_u128(0xA0 + u128::from(id.unsigned_abs()))),
                0.0,
            );
        }
        if let Some(sky) = east_sky {
            fixture.give_parcel_environment(RegionLocalParcelId(2), sky);
        }
        fixture.into_region(RegionConfig::default())
    }

    /// **A pass is paid for on Second Life.** A parcel of somebody else's that
    /// sells an hour's pass for L$ 10 sells one to the client: "You purchased a
    /// pass.", and a balance reply of type `5006` from the buyer to the
    /// parcel's owner, L$ 10 off the buyer's L$ 10 000
    /// (`book/src/gridspec/land.md` § Transactions).
    #[tokio::test]
    async fn a_pass_is_paid_for_on_second_life() -> Result<(), TestError> {
        use sl_proto::{AgentKey, OwnerKey, ParcelKey, RegionLocalParcelId};
        let owner = OwnerKey::Agent(AgentKey::from(uuid::Uuid::from_u128(0x0E)));
        let mut fixture = sl_fake_grid::RegionFixture::new();
        let mut parcel = sl_fake_grid::rect_parcel(
            RegionLocalParcelId(1),
            owner,
            "Gated",
            0.0,
            0.0,
            256.0,
            256.0,
        );
        parcel.pass_price = sl_types::money::LindenAmount(10);
        parcel.pass_hours = 1.0;
        fixture
            .world
            .add_parcel(parcel, ParcelKey::from(uuid::Uuid::from_u128(0xA1)), 0.0);
        let mut running = start_configured(
            vec![fixture.into_region(RegionConfig::default())],
            None,
            ImitatedGrid::SecondLife,
        )
        .await?;
        running
            .commands
            .send(Command::BuyParcelPass {
                local_id: sl_client_tokio::ScopedParcelId::new(
                    running.circuit,
                    RegionLocalParcelId(1),
                ),
            })
            .await?;
        let mut told = None;
        let mut paid = None;
        running
            .wait_until("the pass and its charge", |event| {
                match event {
                    Event::AlertMessage { message, .. } => told = Some(message.clone()),
                    Event::MoneyBalance(balance) if balance.transaction.is_some() => {
                        paid = Some(balance.clone());
                    }
                    _ => {}
                }
                told.is_some() && paid.is_some()
            })
            .await?;
        assert_eq!(told.as_deref(), Some("You purchased a pass."));
        let paid = paid.ok_or("no balance reply")?;
        let transaction = paid.transaction.ok_or("no transaction")?;
        assert_eq!(
            (
                paid.success,
                paid.balance.0,
                transaction.transaction_type,
                transaction.source,
                transaction.dest,
                transaction.amount.0
            ),
            (
                true,
                9_990,
                5006,
                OwnerKey::Agent(running.agent.agent_id()),
                owner,
                10
            )
        );
        assert!(
            paid.description.ends_with("L$10 for a land access pass."),
            "{:?}",
            paid.description
        );
        Ok(())
    }

    /// **The region walks an avatar, and pushes each parcel it walks onto.**
    ///
    /// The forward key, held, walks the client's avatar east over the parcel
    /// line — its own updates say so — and the region pushes East; the back
    /// key walks it home, and West is pushed again. Under the unsolicited
    /// sequence id every time on OpenSim, counted up for the session on
    /// Second Life (`book/src/gridspec/land.md` § the pushes).
    #[tokio::test]
    async fn walking_over_a_parcel_line_pushes_each_parcel() -> Result<(), TestError> {
        use sl_proto::ControlFlags;
        for (imitates, pushes) in [
            (ImitatedGrid::OpenSim, [0, 0]),
            (ImitatedGrid::SecondLife, [1, 2]),
        ] {
            let mut running =
                start_configured(vec![two_parcels(false, None)], None, imitates).await?;
            let avatar = running.agent.agent_id().uuid();
            let mut furthest = 0.0_f32;
            running
                .commands
                .send(Command::SetControls(ControlFlags::AT_POS))
                .await?;
            let east = running
                .wait_for(|event| match event {
                    Event::ObjectUpdated(object) | Event::ObjectAdded(object)
                        if object.full_id.uuid() == avatar =>
                    {
                        furthest = furthest.max(object.motion.position.x);
                        None
                    }
                    Event::ParcelProperties(parcel) if parcel.local_id.0 == 2 => {
                        Some(parcel.sequence_id)
                    }
                    _ => None,
                })
                .await?;
            running
                .commands
                .send(Command::SetControls(ControlFlags::AT_NEG))
                .await?;
            let west = running
                .wait_for(|event| match event {
                    Event::ParcelProperties(parcel) if parcel.local_id.0 == 1 => {
                        Some(parcel.sequence_id)
                    }
                    _ => None,
                })
                .await?;
            running
                .commands
                .send(Command::SetControls(ControlFlags::empty()))
                .await?;
            assert_eq!([east, west], pushes, "{imitates:?}");
            assert!(
                furthest > 130.0,
                "{imitates:?}: the avatar's updates reached {furthest}"
            );
            let stands = running
                .agent
                .with_sim(|sim| sim.arrival_position().position)
                .await;
            assert!(
                stands.x() < 136.0,
                "{imitates:?}: home again, at {stands:?}"
            );
        }
        Ok(())
    }

    /// **A parcel's own environment is served while the estate allows it**,
    /// and on OpenSim only then: a read of East answers its sky where the
    /// estate allows parcel environments, `is_default` with no day where it
    /// does not; its record names the environment's version either way.
    #[tokio::test]
    async fn a_parcel_environment_is_served_while_the_estate_allows_it() -> Result<(), TestError> {
        let mut sky = sl_proto::EnvironmentSettings::default_region();
        "East Parcel Day".clone_into(&mut sky.day_cycle.name);
        sky.env_version = 3;
        for (imitates, allowed, served) in [
            (ImitatedGrid::OpenSim, true, true),
            (ImitatedGrid::OpenSim, false, false),
            (ImitatedGrid::SecondLife, false, true),
        ] {
            let mut running = start_configured(
                vec![two_parcels(allowed, Some(sky.clone()))],
                None,
                imitates,
            )
            .await?;
            let east = running
                .agent
                .with_world(|world, _sim| {
                    world
                        .parcel_by_local_id(sl_proto::RegionLocalParcelId(2))
                        .cloned()
                })
                .await
                .ok_or("no East parcel")?;
            assert_eq!(east.parcel_environment_version, 3, "{imitates:?}");
            assert_eq!(
                east.region_allow_environment_override, allowed,
                "{imitates:?}"
            );
            running
                .commands
                .send(Command::RequestEnvironment { parcel_id: Some(2) })
                .await?;
            let answer = running
                .wait_for(|event| match event {
                    Event::Environment(settings) if settings.parcel_id == 2 => {
                        Some(settings.day_cycle.name.clone())
                    }
                    _ => None,
                })
                .await?;
            assert_eq!(
                answer == "East Parcel Day",
                served,
                "{imitates:?}, allowed {allowed}: {answer:?}"
            );
        }
        Ok(())
    }
}
