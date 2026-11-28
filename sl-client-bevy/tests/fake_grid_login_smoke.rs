//! Smoke tier: the real [`SlClientPlugin`] — its socket-owning network
//! thread, blocking login, retransmission and CAPS polling — in a headless
//! Bevy app against an in-process [`sl_fake_grid`] grid.
//!
//! Behaviour lives in the headless interaction/world tiers; this proves the
//! plumbing those tiers bypass is sound: login → circuit → `RegionHandshake`
//! → `SlEvent` stream → `maintain_world` region/parcel state, plus a chat
//! round-trip out, an object update in, a CAPS event through the long-poll,
//! and a clean logout.

#[cfg(test)]
mod test {
    use std::time::{Duration, Instant};

    use bevy::prelude::*;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        ChatChannel, ChatLogConfig, ChatType, ClientDirectories, Command, InventoryCacheConfig,
        LoginParams, LoginRequest, RegionLocalObjectId, SlAgentParcel, SlCapabilities,
        SlClientPlugin, SlCommand, SlCurrentRegion, SlEvent, SlIdentity, SlParcel, SlParcelOverlay,
        SlRegion, SlRegionIdentity, SlSessionEvent, StartLocation,
    };
    use sl_fake_grid::scenario::{
        STOCK_PARCEL_LOCAL_ID, STOCK_PARCEL_NAME, STOCK_SCRIPTED_OBJECT_LOCAL_ID,
        STOCK_SCRIPTED_OBJECT_POSITION, stock_scripted_object,
    };
    use sl_fake_grid::{AccountConfig, FakeGrid, FakeGridBuilder, ImitatedGrid, RegionConfig};
    use sl_proto::{ObjectKey, ServerEvent};
    use tokio::sync::broadcast;

    /// A boxed error for terse test signatures.
    type TestError = Box<dyn std::error::Error>;

    /// How long any single wait may take before the test fails with the
    /// recorded event tail.
    const WAIT: Duration = Duration::from_secs(15);

    /// How long to sleep between frames while waiting.
    const FRAME_PAUSE: Duration = Duration::from_millis(5);

    /// Every [`SlSessionEvent`] the plugin emitted, in order.
    #[derive(Resource, Default)]
    struct Recorded {
        /// The session events, oldest first.
        events: Vec<SlSessionEvent>,
        /// Every capability map the plugin published.
        capabilities: Vec<std::collections::HashMap<String, String>>,
    }

    /// Appends this frame's events and capability maps to [`Recorded`].
    fn record(
        mut events: MessageReader<SlEvent>,
        mut capabilities: MessageReader<SlCapabilities>,
        mut recorded: ResMut<Recorded>,
    ) {
        for event in events.read() {
            recorded.events.push(event.0.clone());
        }
        for caps in capabilities.read() {
            recorded.capabilities.push(caps.0.clone());
        }
    }

    /// The grid, the app logged into it, and the grid-side handles.
    struct Harness {
        /// The tokio runtime hosting the grid's tasks (must outlive the grid).
        runtime: tokio::runtime::Runtime,
        /// The grid (dropping it shuts everything down).
        grid: FakeGrid,
        /// The headless app running the real client plugin.
        app: App,
        /// Login notices, subscribed before the app starts.
        logins: broadcast::Receiver<sl_fake_grid::LoginNotice>,
    }

    impl Harness {
        /// Starts a grid with one account on the stock region and builds (but
        /// does not step) a headless app logging into it.
        fn start(channel: &str) -> Result<Self, TestError> {
            Self::start_in(channel, RegionConfig::default())
        }

        /// [`start`](Self::start) against a grid serving `region`.
        fn start_in(channel: &str, region: RegionConfig) -> Result<Self, TestError> {
            Self::start_requesting(channel, region, None)
        }

        /// [`start_in`](Self::start_in), with the plugin's seed requests
        /// asking for `requested` instead of the client's own list.
        fn start_requesting(
            channel: &str,
            region: RegionConfig,
            requested: Option<std::sync::Arc<[String]>>,
        ) -> Result<Self, TestError> {
            Self::start_with(channel, region, requested, ImitatedGrid::default())
        }

        /// The harness every other constructor builds: a grid of flavour
        /// `imitates` serving `region`, and an app whose seeds ask for
        /// `requested`.
        fn start_with(
            channel: &str,
            region: RegionConfig,
            requested: Option<std::sync::Arc<[String]>>,
            imitates: ImitatedGrid,
        ) -> Result<Self, TestError> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let grid = runtime.block_on(
                FakeGridBuilder::new()
                    .account(AccountConfig::new("Test", "User", "password"))
                    .imitates(imitates)
                    .region(region)
                    .event_queue_hold(Duration::from_secs(2))
                    .start(),
            )?;
            let logins = grid.logins();
            let params = LoginParams {
                login_uri: grid.login_uri(),
                request: LoginRequest::new(
                    "Test",
                    "User",
                    "password",
                    StartLocation::Last,
                    channel,
                    "0.0",
                ),
            };
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .add_plugins(SlClientPlugin {
                    params: Some(params),
                    diagnostics: false,
                    circuit_probe: sl_client_bevy::CircuitProbe::Off,
                    region_handshake_reply_flags:
                        sl_client_bevy::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
                    chat_log_config: ChatLogConfig::default(),
                    directories: ClientDirectories::default(),
                    account_dirs: None,
                    inventory_cache_config: InventoryCacheConfig::default(),
                    background_inventory_fetch: false,
                    fetch_server_chat_history: false,
                    offline: false,
                    requested_capabilities: requested,
                    task_inventory_reply_grace: None,
                    logout_timeout: None,
                })
                .init_resource::<Recorded>()
                // After the plugin's `(drive, maintain_world)` chain so a
                // frame's world state and its events are observed together.
                .add_systems(PostUpdate, record);
            Ok(Self {
                runtime,
                grid,
                app,
                logins,
            })
        }

        /// Steps frames until `done` returns `Some`, or fails after [`WAIT`]
        /// with the recorded event tail.
        fn step_until<T>(
            &mut self,
            what: &str,
            mut done: impl FnMut(&mut App) -> Option<T>,
        ) -> Result<T, TestError> {
            let deadline = Instant::now().checked_add(WAIT).ok_or("clock overflow")?;
            loop {
                self.app.update();
                if let Some(value) = done(&mut self.app) {
                    return Ok(value);
                }
                if Instant::now() >= deadline {
                    let tail: Vec<String> = self
                        .recorded()
                        .events
                        .iter()
                        .rev()
                        .take(12)
                        .map(|event| {
                            let text = format!("{event:?}");
                            text.chars().take(160).collect::<String>()
                        })
                        .collect();
                    return Err(
                        format!("timed out waiting for {what}; last events: {tail:#?}").into(),
                    );
                }
                std::thread::sleep(FRAME_PAUSE);
            }
        }

        /// Steps frames until an event matching `pick` has been recorded.
        fn wait_for_event<T>(
            &mut self,
            what: &str,
            mut pick: impl FnMut(&SlSessionEvent) -> Option<T>,
        ) -> Result<T, TestError> {
            self.step_until(what, |app| {
                app.world()
                    .resource::<Recorded>()
                    .events
                    .iter()
                    .find_map(&mut pick)
            })
        }

        /// Steps frames until the grid has broadcast a matching [`ServerEvent`]
        /// on `events` (drained without blocking the frame thread).
        fn wait_for_server_event<T>(
            &mut self,
            what: &str,
            events: &mut broadcast::Receiver<ServerEvent>,
            mut pick: impl FnMut(&ServerEvent) -> Option<T>,
        ) -> Result<T, TestError> {
            self.step_until(what, |_app| {
                while let Ok(event) = events.try_recv() {
                    if let Some(value) = pick(&event) {
                        return Some(value);
                    }
                }
                None
            })
        }

        /// The recorded events and capability maps.
        fn recorded(&self) -> &Recorded {
            self.app.world().resource::<Recorded>()
        }

        /// Steps frames until a login notice arrives on the broadcast.
        fn poll_login_notice(&mut self) -> Result<sl_fake_grid::LoginNotice, TestError> {
            let mut notice = None;
            let deadline = Instant::now().checked_add(WAIT).ok_or("clock overflow")?;
            while notice.is_none() {
                self.app.update();
                if let Ok(received) = self.logins.try_recv() {
                    notice = Some(received);
                } else if Instant::now() >= deadline {
                    return Err("timed out waiting for the grid's login notice".into());
                } else {
                    std::thread::sleep(FRAME_PAUSE);
                }
            }
            notice.ok_or_else(|| "no login notice".into())
        }

        /// Writes a command into the plugin's `SlCommand` message stream.
        fn command(&mut self, command: Command) {
            self.app.world_mut().write_message(SlCommand(command));
        }
    }

    /// Login, circuit, handshake, world state, chat out, object in, CAPS in,
    /// logout — the whole pipeline, in order.
    #[test]
    fn bevy_client_logs_in_and_round_trips_world_state() -> Result<(), TestError> {
        let mut harness = Harness::start("sl-fake-grid-bevy-smoke")?;
        let agent = harness.poll_login_notice().and_then(|notice| {
            harness
                .runtime
                .block_on(harness.grid.agent(&notice))
                .ok_or_else(|| "no live session for the login notice".into())
        })?;
        let mut server_events = agent.events();

        // 1. Login + circuit: the handshake lands, the identity is stamped.
        harness.wait_for_event("CircuitEstablished", |event| {
            matches!(event, SlSessionEvent::CircuitEstablished { .. }).then_some(())
        })?;
        harness.wait_for_event("RegionHandshakeComplete", |event| {
            matches!(event, SlSessionEvent::RegionHandshakeComplete).then_some(())
        })?;
        let identity = harness.app.world().resource::<SlIdentity>();
        assert_eq!(identity.agent_id, Some(agent.agent_id()));
        assert_eq!(
            identity.map_server_url.as_ref(),
            Some(&harness.grid.login_uri())
        );

        // 2. World state through `maintain_world`: one current region carrying
        //    the stock identity, a complete overlay, the stock parcel as the
        //    agent's parcel and as the region's child entity.
        let expected_handle = sl_proto::RegionHandle::from_grid(
            RegionConfig::default().grid_x,
            RegionConfig::default().grid_y,
        );
        harness
            .step_until("the current region's identity", |app| {
                let mut query = app
                    .world_mut()
                    .query_filtered::<(&SlRegion, &SlRegionIdentity), With<SlCurrentRegion>>();
                let regions: Vec<(sl_proto::RegionHandle, Option<String>)> = query
                    .iter(app.world())
                    .map(|(region, identity)| {
                        (
                            region.handle,
                            identity.0.sim_name.as_ref().map(ToString::to_string),
                        )
                    })
                    .collect();
                (regions.len() == 1).then_some(regions)
            })
            .map(|regions| {
                assert_eq!(
                    regions,
                    vec![(expected_handle, Some(RegionConfig::default().name))]
                );
            })?;
        harness.step_until("a complete parcel overlay", |app| {
            app.world()
                .resource::<SlParcelOverlay>()
                .is_complete()
                .then_some(())
        })?;
        let agent_parcel = harness.step_until("the agent's parcel", |app| {
            app.world().resource::<SlAgentParcel>().current.clone()
        })?;
        assert_eq!(agent_parcel.name, STOCK_PARCEL_NAME);
        assert_eq!(agent_parcel.local_id, STOCK_PARCEL_LOCAL_ID);
        assert!(agent_parcel.allow_fly());
        assert!(harness.app.world().resource::<SlAgentParcel>().can_fly);
        harness.step_until("the parcel entity under the region", |app| {
            let mut query = app.world_mut().query::<&SlParcel>();
            query
                .iter(app.world())
                .any(|parcel| parcel.0.name == STOCK_PARCEL_NAME)
                .then_some(())
        })?;

        // 3. Stock content: the greeting, the stock prim, the features fetched
        //    over the Bevy CAPS path, and a seed grant with an event queue.
        harness.wait_for_event("the arrival greeting", |event| match event {
            SlSessionEvent::ChatReceived(chat)
                if chat.message.contains("Welcome to the fake grid") =>
            {
                Some(())
            }
            _ => None,
        })?;
        let stock_prim =
            harness.wait_for_event("the stock prim's ObjectAdded", |event| match event {
                SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)
                    if object.full_id == stock_scripted_object() =>
                {
                    Some((object.local_id, object.motion.position.clone()))
                }
                _ => None,
            })?;
        assert_eq!(
            stock_prim,
            (
                STOCK_SCRIPTED_OBJECT_LOCAL_ID,
                STOCK_SCRIPTED_OBJECT_POSITION
            )
        );
        // The region's ground: every one of its land patches through the
        // real UDP path, each stamped with the region handle.
        harness.step_until("the region's 256 land patches", |app| {
            let patches: Vec<(u32, u32)> = app
                .world()
                .resource::<Recorded>()
                .events
                .iter()
                .filter_map(|event| match event {
                    SlSessionEvent::TerrainPatch(patch)
                        if patch.layer == sl_proto::TerrainLayerType::Land
                            && patch.region_handle == expected_handle =>
                    {
                        Some((patch.patch_x, patch.patch_y))
                    }
                    _ => None,
                })
                .collect();
            (patches.len() >= 256).then_some(patches)
        })?;

        // The harness grid imitates Second Life, whose SimulatorFeatures has no
        // `OpenSimExtras` key: the tile server the block would have carried
        // arrives in the login response instead, and the reply is recognisable
        // by the voice backend it does name.
        harness
            .wait_for_event("SimulatorFeatures over CAPS", |event| match event {
                SlSessionEvent::SimulatorFeatures(features) => Some((
                    features.open_sim_extras.is_some(),
                    features.voice_server_type.clone(),
                )),
                _ => None,
            })
            .map(|(has_extras, voice_server_type)| {
                assert!(!has_extras);
                assert_eq!(voice_server_type.as_deref(), Some("webrtc"));
            })?;
        harness.step_until("the capability map", |app| {
            app.world()
                .resource::<Recorded>()
                .capabilities
                .iter()
                .any(|caps| caps.contains_key("EventQueueGet"))
                .then_some(())
        })?;

        // 4. Chat out: a Bevy `SlCommand` reaches the grid as a ServerEvent.
        harness.command(Command::Chat {
            message: "hello from bevy".to_owned(),
            chat_type: ChatType::Normal,
            channel: ChatChannel(0),
        });
        harness.wait_for_server_event(
            "the chat line on the grid",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat { message, .. } if message == "hello from bevy" => Some(()),
                _ => None,
            },
        )?;

        // 5. Object in: a prim pushed grid-side arrives as ObjectAdded with its
        //    key, id, position and scale; a KillObject removes it again.
        let key = ObjectKey::from(uuid::Uuid::from_u128(0x1234_5678));
        let local_id = RegionLocalObjectId(0x1234);
        let position = sl_proto::Vector {
            x: 10.0,
            y: 20.0,
            z: 30.0,
        };
        let scale = sl_proto::Vector {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        };
        let prim = sl_fake_grid::box_prim(
            local_id,
            key,
            agent.agent_id(),
            position.clone(),
            scale.clone(),
        );
        harness.runtime.block_on(agent.with_sim(|sim| {
            sim.send_object_update(std::slice::from_ref(&prim), 0xFFFF, Instant::now())
        }))?;
        let added =
            harness.wait_for_event("the pushed prim's ObjectAdded", |event| match event {
                SlSessionEvent::ObjectAdded(object) if object.full_id == key => Some((
                    object.local_id,
                    object.motion.position.clone(),
                    object.scale.clone(),
                )),
                _ => None,
            })?;
        assert_eq!(added, (local_id, position, scale));
        harness
            .runtime
            .block_on(agent.with_sim(|sim| sim.send_kill_object(&[local_id], Instant::now())))?;
        harness.wait_for_event("ObjectRemoved for the pushed prim", |event| match event {
            SlSessionEvent::ObjectRemoved {
                local_id: removed, ..
            } if removed.id() == local_id => Some(()),
            _ => None,
        })?;

        // 6. A CAPS event through the real long-poll: a renamed parcel record
        //    updates the agent parcel the network thread mirrors.
        let renamed = {
            let mut record = agent_parcel.clone();
            record.name = "Renamed by the grid".to_owned();
            record
        };
        harness
            .runtime
            .block_on(agent.with_sim(|sim| sim.enqueue_parcel_properties(&renamed)));
        harness.step_until("the renamed agent parcel", |app| {
            app.world()
                .resource::<SlAgentParcel>()
                .current
                .as_ref()
                .is_some_and(|parcel| parcel.name == "Renamed by the grid")
                .then_some(())
        })?;

        // 7. Logout: a clean LoggedOut, and the grid sees the request.
        harness.command(Command::Logout);
        harness.wait_for_server_event("the logout on the grid", &mut server_events, |event| {
            matches!(event, ServerEvent::LoggedOut).then_some(())
        })?;
        harness.wait_for_event("LoggedOut", |event| {
            matches!(event, SlSessionEvent::LoggedOut).then_some(())
        })?;
        assert!(
            !harness
                .recorded()
                .events
                .iter()
                .any(|event| matches!(event, SlSessionEvent::Disconnected(_))),
            "a clean logout never reports a disconnect"
        );
        Ok(())
    }

    /// Another avatar reaches the Bevy client: the catalogue's NPC arrives as
    /// an avatar-pcode object with its name-values, its appearance names the
    /// bakes in their avatar-texture slots, its animation is listed, and the
    /// box it wears arrives parented to it. This is the plugin-tier half of
    /// NPC support; drawing the avatar is the full-stack tier's business.
    /// The plugin's seed request asks for the list it was given, not the
    /// client's own: the region's map holds the names asked for and nothing
    /// else — the override a capability survey runs on, as the tokio client's
    /// `set_requested_capabilities` is.
    #[test]
    fn bevy_client_asks_for_the_capabilities_it_was_given() -> Result<(), TestError> {
        let requested: std::sync::Arc<[String]> = ["EventQueueGet", "SimulatorFeatures"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut harness = Harness::start_requesting(
            "sl-fake-grid-bevy-requested",
            RegionConfig::default(),
            Some(std::sync::Arc::clone(&requested)),
        )?;
        let granted = harness.step_until("the capability map", |app| {
            app.world()
                .resource::<Recorded>()
                .capabilities
                .first()
                .cloned()
        })?;
        let mut names: Vec<&str> = granted.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, vec!["EventQueueGet", "SimulatorFeatures"]);
        Ok(())
    }

    /// A set on a grid that answers it with a bare `{success: true}` — the
    /// OpenSim flavour, as live OpenSim does — still ends in the stored
    /// environment: the driver asks for it where the reply leaves it out.
    #[test]
    fn bevy_client_fetches_the_environment_a_bare_reply_left_out() -> Result<(), TestError> {
        const DAY_LENGTH: i32 = 7_200;
        // OpenSim serves a parcel's own environment only while the estate
        // allows parcel environments, so the stock region here does.
        let mut world = sl_fake_grid::scenario::default_world();
        world.allow_parcel_environments();
        let region = sl_fake_grid::RegionFixture {
            world,
            assets: sl_fake_grid::scenario::default_assets(),
            ..sl_fake_grid::RegionFixture::new()
        }
        .into_region(RegionConfig::default());
        let mut harness = Harness::start_with(
            "sl-fake-grid-bevy-environment",
            region,
            None,
            ImitatedGrid::OpenSim,
        )?;
        harness.step_until("the capability map", |app| {
            app.world()
                .resource::<Recorded>()
                .capabilities
                .iter()
                .any(|caps| caps.contains_key("ExtEnvironment"))
                .then_some(())
        })?;
        harness.command(Command::SetEnvironment {
            parcel_id: Some(STOCK_PARCEL_LOCAL_ID.0),
            track_no: None,
            update: Box::new(sl_client_bevy::EnvironmentUpdate {
                day_length: Some(DAY_LENGTH),
                ..sl_client_bevy::EnvironmentUpdate::default()
            }),
        });
        let stored = harness.wait_for_event("the stored environment", |event| match event {
            SlSessionEvent::Environment(environment) => {
                Some((environment.parcel_id, environment.day_length))
            }
            _ => None,
        })?;
        assert_eq!(stored, (STOCK_PARCEL_LOCAL_ID.0, DAY_LENGTH));
        Ok(())
    }

    #[test]
    fn bevy_client_sees_the_catalogue_npc() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{
            NPC_AGENT, NPC_ANIMATION, NPC_ATTACHMENT_LOCAL_ID, NPC_LOCAL_ID, npc,
        };

        let fixture_npc = npc();
        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut harness = Harness::start_in("sl-fake-grid-bevy-npc", region)?;
        harness.poll_login_notice()?;

        let body = harness.wait_for_event("the NPC's avatar object", |event| match event {
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_LOCAL_ID =>
            {
                Some((**object).clone())
            }
            _ => None,
        })?;
        assert_eq!(body.pcode, sl_proto::pcode::AVATAR);
        assert_eq!(body.full_id.uuid(), NPC_AGENT);
        assert!(
            body.name_values()
                .iter()
                .any(|pair| pair.name == "FirstName" && pair.value == "Catalogue"),
            "the NPC arrived unnamed: {:?}",
            body.name_value
        );

        let appearance = harness.wait_for_event("the NPC's appearance", |event| match event {
            SlSessionEvent::AvatarAppearance(appearance)
                if appearance.avatar_id.uuid() == NPC_AGENT =>
            {
                Some((**appearance).clone())
            }
            _ => None,
        })?;
        for bake in &fixture_npc.appearance.bakes {
            assert_eq!(
                appearance.texture_entry.texture_id(bake.slot),
                Some(bake.texture),
                "the bake for slot {} did not reach the client",
                bake.slot
            );
        }

        let animations = harness.wait_for_event("the NPC's animations", |event| match event {
            SlSessionEvent::AvatarAnimation {
                avatar_id,
                animations,
                ..
            } if avatar_id.uuid() == NPC_AGENT => Some(animations.clone()),
            _ => None,
        })?;
        assert!(
            animations
                .iter()
                .any(|animation| animation.anim_id == NPC_ANIMATION),
            "the NPC is not playing its animation: {animations:?}"
        );

        let attachment = harness.wait_for_event("the NPC's attachment", |event| match event {
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)
                if object.local_id == NPC_ATTACHMENT_LOCAL_ID =>
            {
                Some((**object).clone())
            }
            _ => None,
        })?;
        assert_eq!(attachment.parent_id, NPC_LOCAL_ID);
        Ok(())
    }

    /// The catalogue's **seated** NPC reaches the client sitting: its avatar
    /// object names the bench as its parent and carries the sit offset, which
    /// is parent-relative.
    ///
    /// This is the one case where an avatar's own position is not region-local,
    /// so a client that read it as a region position would place the body half
    /// a metre above the region's south-west corner. Asserted on the wire
    /// values here; where the body is *drawn* is the full-stack tier's
    /// business.
    #[test]
    fn bevy_client_sees_the_seated_npc() -> Result<(), TestError> {
        use sl_fake_grid::fixtures::catalogue::{
            SEAT_LOCAL_ID, SEATED_NPC_AGENT, SEATED_NPC_LOCAL_ID, SEATED_NPC_SIT_OFFSET_Z,
        };

        let region = sl_fake_grid::catalogue().into_region(RegionConfig::default());
        let mut harness = Harness::start_in("sl-fake-grid-bevy-seated-npc", region)?;
        harness.poll_login_notice()?;

        let body =
            harness.wait_for_event("the seated NPC's avatar object", |event| match event {
                SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)
                    if object.local_id == SEATED_NPC_LOCAL_ID =>
                {
                    Some((**object).clone())
                }
                _ => None,
            })?;
        assert_eq!(body.pcode, sl_proto::pcode::AVATAR);
        assert_eq!(body.full_id.uuid(), SEATED_NPC_AGENT);
        assert_eq!(body.parent_id, SEAT_LOCAL_ID);
        assert!(
            (body.motion.position.z - SEATED_NPC_SIT_OFFSET_Z).abs() < 1e-3,
            "the sit offset did not reach the client: {:?}",
            body.motion.position
        );

        // The seat itself is an ordinary in-world prim, and arrives as one.
        let seat = harness.wait_for_event("the bench", |event| match event {
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)
                if object.local_id == SEAT_LOCAL_ID =>
            {
                Some((**object).clone())
            }
            _ => None,
        })?;
        assert_eq!(seat.parent_id, sl_proto::RegionLocalObjectId(0));
        Ok(())
    }

    /// Two apps against two grids in one process: ephemeral ports and
    /// per-app network threads keep them independent.
    #[test]
    fn two_bevy_clients_run_against_two_grids() -> Result<(), TestError> {
        let mut first = Harness::start("sl-fake-grid-bevy-smoke-a")?;
        let mut second = Harness::start("sl-fake-grid-bevy-smoke-b")?;
        assert_ne!(first.grid.http_port(), second.grid.http_port());
        for harness in [&mut first, &mut second] {
            harness.poll_login_notice()?;
            harness.wait_for_event("RegionHandshakeComplete", |event| {
                matches!(event, SlSessionEvent::RegionHandshakeComplete).then_some(())
            })?;
        }
        let first_id = first.app.world().resource::<SlIdentity>().agent_id;
        let second_id = second.app.world().resource::<SlIdentity>().agent_id;
        assert!(first_id.is_some() && second_id.is_some());
        // Two grids mint two different agent ids for the same account name.
        assert_ne!(first_id, second_id);
        for harness in [&mut first, &mut second] {
            harness.command(Command::Logout);
            harness.wait_for_event("LoggedOut", |event| {
                matches!(event, SlSessionEvent::LoggedOut).then_some(())
            })?;
        }
        Ok(())
    }
}
