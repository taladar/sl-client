//! Smoke tier: a scripted object on a real grid talking `@` to a real viewer.
//!
//! Every other RLV test in the workspace stops at a function boundary — the
//! parser is handed a string, the state machine is handed a command, the intake
//! is handed a line. This tier hands nothing to anything: an object on an
//! in-process [`sl_fake_grid`] grid says `llOwnerSay("@detach=n")` over real
//! UDP, and the assertion is what comes back out of the socket on the other
//! side. It is the only place the *whole* surface is exercised —
//! `ChatFromSimulator` → the owner-say gate → the state machine → the reply
//! queue → `ChatFromViewer` → the grid — and the only one that would notice if
//! any seam between them were left unwired.
//!
//! It runs the real [`SlClientPlugin`] (its socket-owning network thread,
//! blocking login, retransmission) and the real [`RlvIntakePlugin`], with no
//! stand-ins between them. What it does *not* run is the UI: the four RLVa
//! windows need the whole widget scaffold, and what they draw is already pinned
//! by the crate's own unit tests. The state they draw is asserted here directly.

#[cfg(test)]
mod test {
    use std::time::{Duration, Instant};

    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, ChatChannel, ChatLogConfig, ChatSource, ChatType, ClientDirectories,
        InventoryCacheConfig, InventoryKey, LoginParams, LoginRequest, ObjectKey, PrimLod,
        Rotation, SlClientPlugin, SlEvent, SlSessionEvent, StartLocation, Vector,
    };
    use sl_fake_grid::{AccountConfig, FakeGrid, FakeGridBuilder, PrimFixture, RegionConfig};
    use sl_proto::ServerEvent;
    use sl_rlv::RlvBehaviour;
    use sl_settings::{Scope, SettingValue, SettingsStore};
    use sl_viewer_notifications::ShowNotification;
    use sl_viewer_rlv::intake::{
        NOTIFY_TOGGLED_OFF, NOTIFY_TOGGLED_ON, RlvConsoleQueue, RlvIntakePlugin, RlvObjectWatch,
    };
    use sl_viewer_settings::ViewerSettings;
    use sl_viewer_world_api::rlv::{
        RlvConsoleKind, RlvSession, SETTING_DEBUG, SETTING_ENABLE_TEMP_ATTACH, SETTING_MAIN,
        is_temp_attachment, register_settings, swallows_owner_say,
    };
    use sl_viewer_world_api::{INITIAL_TREE_TIER, ObjectState, ShapeFingerprint, TrackedObject};
    use tokio::sync::broadcast;
    use uuid::Uuid;

    /// A boxed error for terse test signatures.
    type TestError = Box<dyn std::error::Error>;

    /// How long any single wait may take before the test fails.
    const WAIT: Duration = Duration::from_secs(15);

    /// How long to sleep between frames while waiting.
    const FRAME_PAUSE: Duration = Duration::from_millis(5);

    /// How many frames [`Harness::settle`] gives the intake to act. Generous,
    /// because the assertion it precedes is that it did *not*.
    const SETTLE_FRAMES: u32 = 30;

    /// The channel the test's queries and subscriptions name. Any positive
    /// channel that is not the debug channel would do; a script picks one the
    /// same way.
    const REPLY_CHANNEL: i32 = 2222;

    /// The collar — the object that owner-says at the viewer.
    const COLLAR: Uuid = Uuid::from_u128(0xc0_11a2);

    /// The temporary attachment: a prim the grid attaches to the agent naming
    /// *itself* as the item it came from, which is what makes it temporary.
    const TEMP_ATTACHMENT: Uuid = Uuid::from_u128(0x7e_11a2);

    /// The attachment point the temporary attachment is worn on. Any non-zero
    /// point would do; the gate reads only that there *is* one.
    const RIGHT_HAND: u8 = 6;

    /// The time dilation a simulator sends when it is keeping up.
    const REAL_TIME_DILATION: u16 = 0xFFFF;

    /// Every [`SlSessionEvent`] the plugin emitted and every notification the
    /// intake raised, in order — the "did the wire message actually arrive" and
    /// "was the user told" halves of each assertion.
    #[derive(Resource, Default)]
    struct Recorded {
        /// The session events, oldest first.
        events: Vec<SlSessionEvent>,
        /// The catalogue names of the notifications raised, oldest first.
        notifications: Vec<&'static str>,
    }

    /// Mirrors the wire's objects into the viewer's [`ObjectState`], which is
    /// what the owner-say gate asks whether a speaker is a temporary
    /// attachment.
    ///
    /// The production ingest is `sl_viewer_world_objects::objects::apply_object`
    /// and it is not here: it builds geometry, and this tier deliberately runs
    /// no renderer. What it fills is not re-derived either — the two fields the
    /// gate reads come off the arriving [`Object`] through the *same*
    /// accessors production uses, so this stays a mirror rather than a second
    /// implementation of the rule under test. (The ingest's own handling of
    /// them — keeping the item id across a nameless update, dropping it on
    /// detach — is pinned in `sl-viewer-world-objects`.)
    fn mirror_objects(
        mut commands: Commands,
        mut events: MessageReader<SlEvent>,
        mut objects: ResMut<ObjectState>,
    ) {
        for event in events.read() {
            // A kill takes the object out of the mirror, which is how the
            // expiry pass tells an attachment came off.
            if let SlSessionEvent::ObjectRemoved { local_id, .. } = &event.0 {
                let _removed = objects.remove_object(*local_id, &mut commands);
                continue;
            }
            let (SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object)) =
                &event.0
            else {
                continue;
            };
            let scoped = object.scoped_id();
            // Reuse the entities of an object already mirrored, so a stream of
            // updates does not spawn a fresh pair every frame.
            let (entity, geometry) = objects.objects().get(&scoped).map_or_else(
                || (commands.spawn_empty().id(), commands.spawn_empty().id()),
                |tracked| (tracked.entity, tracked.geometry),
            );
            objects.insert_tracked(
                scoped,
                TrackedObject {
                    entity,
                    full_key: object.full_id,
                    geometry,
                    shape: ShapeFingerprint::of(object),
                    parent: scoped,
                    is_root: object.parent_id.get() == 0,
                    parented: false,
                    attachment_point: object.attachment_point_id(),
                    attachment_item: object.attachment_item_id(),
                    owner_id: AgentKey::from(object.owner_id),
                    update_flags: object.update_flags,
                    click_action: object.click_action,
                    material: object.material,
                    extra: object.extra.clone(),
                    texture_animation: object.texture_animation,
                    particles: object.particles.clone(),
                    text: object.text.clone(),
                    text_color: object.text_color,
                    face_entities: Vec::new(),
                    prim_lod: PrimLod::FINEST,
                    tree_tier: INITIAL_TREE_TIER,
                    animated: false,
                    texture_entry: object.texture_entry.clone(),
                    media_url: None,
                    scale: Vec3::ONE,
                    local_echo: false,
                },
            );
        }
    }

    /// Appends this frame's events and notifications to [`Recorded`].
    fn record(
        mut events: MessageReader<SlEvent>,
        mut notifications: MessageReader<ShowNotification>,
        mut recorded: ResMut<Recorded>,
    ) {
        for event in events.read() {
            recorded.events.push(event.0.clone());
        }
        for notification in notifications.read() {
            recorded.notifications.push(notification.template);
        }
    }

    /// The grid, the app logged into it, and the grid-side handles.
    struct Harness {
        /// The tokio runtime hosting the grid's tasks (must outlive the grid).
        runtime: tokio::runtime::Runtime,
        /// The grid (dropping it shuts everything down).
        grid: FakeGrid,
        /// The headless app running the client plugin and the RLV intake.
        app: App,
        /// Login notices, subscribed before the app starts.
        logins: broadcast::Receiver<sl_fake_grid::LoginNotice>,
    }

    impl Harness {
        /// Starts a grid with one account and builds (but does not step) a
        /// headless app logging into it with RLV `enabled` or not.
        ///
        /// The master switch is set *before* the first frame on purpose: this
        /// is the state a user who turned RLV on is in every session after,
        /// and it is the state the gate has to be right in.
        fn start(enabled: bool) -> Result<Self, TestError> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let grid = runtime.block_on(
                FakeGridBuilder::new()
                    .account(AccountConfig::new("Test", "User", "password"))
                    .region(RegionConfig::default())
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
                    "sl-fake-grid-rlv",
                    "0.0",
                ),
            };
            let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
            register_settings(&mut settings);
            settings.set(Scope::Global, SETTING_MAIN, SettingValue::Bool(enabled));
            // The console echo is the only window into what the intake did that
            // does not require the UI, so this tier always wants it.
            settings.set(Scope::Global, SETTING_DEBUG, SettingValue::Bool(true));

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
                    requested_capabilities: None,
                    task_inventory_reply_grace: None,
                    logout_timeout: None,
                })
                .insert_resource(settings)
                .init_resource::<RlvSession>()
                .add_plugins(RlvIntakePlugin)
                .init_resource::<ObjectState>()
                .init_resource::<Recorded>()
                // Unordered against the intake: an object's update arrives many
                // frames before anything it says, and both systems read the
                // same message queue with their own cursors.
                .add_systems(Update, mirror_objects)
                .add_systems(PostUpdate, record);
            Ok(Self {
                runtime,
                grid,
                app,
                logins,
            })
        }

        /// Steps frames until `done` returns `Some`, or fails after [`WAIT`].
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
                    let console: Vec<String> = self
                        .app
                        .world()
                        .resource::<RlvSession>()
                        .console()
                        .iter()
                        .rev()
                        .take(12)
                        .map(|line| format!("{}{}", line.kind.prefix(), line.text))
                        .collect();
                    return Err(format!(
                        "timed out waiting for {what}; last console lines: {console:#?}"
                    )
                    .into());
                }
                std::thread::sleep(FRAME_PAUSE);
            }
        }

        /// Steps frames until the grid has broadcast a matching [`ServerEvent`].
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

        /// Steps frames until a login notice arrives, then resolves the grid's
        /// live agent handle for it.
        fn logged_in_agent(&mut self) -> Result<sl_fake_grid::FakeAgent, TestError> {
            let deadline = Instant::now().checked_add(WAIT).ok_or("clock overflow")?;
            let notice = loop {
                self.app.update();
                if let Ok(received) = self.logins.try_recv() {
                    break received;
                }
                if Instant::now() >= deadline {
                    return Err("timed out waiting for the grid's login notice".into());
                }
                std::thread::sleep(FRAME_PAUSE);
            };
            self.runtime
                .block_on(self.grid.agent(&notice))
                .ok_or_else(|| "no live session for the login notice".into())
        }

        /// Steps frames until the circuit and the region handshake are up, so
        /// the grid can push chat at a client that will hear it.
        fn wait_until_in_world(&mut self) -> Result<(), TestError> {
            type Matcher = fn(&SlSessionEvent) -> bool;
            const MILESTONES: &[(&str, Matcher)] = &[
                ("CircuitEstablished", |event| {
                    matches!(event, SlSessionEvent::CircuitEstablished { .. })
                }),
                ("RegionHandshakeComplete", |event| {
                    matches!(event, SlSessionEvent::RegionHandshakeComplete)
                }),
            ];
            for &(what, matches_event) in MILESTONES {
                self.step_until(what, |app| {
                    app.world()
                        .resource::<Recorded>()
                        .events
                        .iter()
                        .any(&matches_event)
                        .then_some(())
                })?;
            }
            Ok(())
        }

        /// Move the `RestrainedLove` master switch, as the RLVa menu does, and
        /// let the frame that notices it run.
        fn set_rlv(&mut self, enabled: bool) {
            self.set_rlv_flag(SETTING_MAIN, enabled);
        }

        /// Move one of the RLV boolean settings, as its RLVa menu entry does,
        /// and let the frames that notice it run.
        fn set_rlv_flag(&mut self, name: &str, enabled: bool) {
            self.app.world_mut().resource_mut::<ViewerSettings>().set(
                Scope::Global,
                name,
                SettingValue::Bool(enabled),
            );
            self.settle();
        }

        /// Step enough frames for anything the intake was going to do to have
        /// happened — the wait an assertion that *nothing* happened needs, since
        /// there is no event to key it off.
        fn settle(&mut self) {
            for _frame in 0..SETTLE_FRAMES {
                self.app.update();
                std::thread::sleep(FRAME_PAUSE);
            }
        }

        /// The RLV state machine the intake fills.
        fn session(&self) -> &RlvSession {
            self.app.world().resource::<RlvSession>()
        }
    }

    /// Anything the viewer has said on [`REPLY_CHANNEL`] so far, or `None` if
    /// it has said nothing there — the shape "no answer was chatted back" needs.
    fn drain_reply_channel(events: &mut broadcast::Receiver<ServerEvent>) -> Option<String> {
        while let Ok(event) = events.try_recv() {
            if let ServerEvent::Chat {
                message, channel, ..
            } = event
                && channel == ChatChannel(REPLY_CHANNEL)
            {
                return Some(message);
            }
        }
        None
    }

    /// Say `line` at the viewer as `COLLAR` would: `llOwnerSay` is
    /// `CHAT_TYPE_OWNER` from an object source, which is the exact shape the
    /// gate admits and the only one it does.
    fn owner_say(
        harness: &Harness,
        agent: &sl_fake_grid::FakeAgent,
        line: &str,
    ) -> Result<(), TestError> {
        owner_say_from(harness, agent, COLLAR, line)
    }

    /// The same, from a named speaker — for a test where *which* object spoke
    /// is the thing under test.
    fn owner_say_from(
        harness: &Harness,
        agent: &sl_fake_grid::FakeAgent,
        speaker: Uuid,
        line: &str,
    ) -> Result<(), TestError> {
        harness.runtime.block_on(agent.with_sim(|sim| {
            sim.send_chat_from_simulator(
                "Collar",
                ChatSource::Object(ObjectKey::from(speaker)),
                agent.agent_id().uuid(),
                ChatType::Owner,
                1,
                Vector {
                    x: 128.0,
                    y: 128.0,
                    z: 25.0,
                },
                line,
                agent.now(),
            )
        }))?;
        Ok(())
    }

    /// Have the grid attach [`TEMP_ATTACHMENT`] to the agent as a temporary
    /// attachment, wait until the viewer's mirror agrees it is one, and
    /// answer its region-local id.
    ///
    /// `attached_to` writes the point into the state byte and the item id
    /// into the `AttachItemID` name-value the way a simulator does; naming the
    /// object's own id there is what makes it *temporary*.
    fn attach_temp(
        harness: &mut Harness,
        agent: &sl_fake_grid::FakeAgent,
    ) -> Result<sl_proto::RegionLocalObjectId, TestError> {
        let now = agent.now();
        let owner = agent.agent_id();
        let local_id = harness.runtime.block_on(agent.with_world(|world, sim| {
            let local_id = world.mint_local_id();
            let object = PrimFixture::boxed(
                local_id,
                ObjectKey::from(TEMP_ATTACHMENT),
                owner,
                Vector {
                    x: 128.0,
                    y: 128.0,
                    z: 25.0,
                },
                Vector {
                    x: 0.2,
                    y: 0.2,
                    z: 0.2,
                },
            )
            .attached_to(
                world.avatar_local_id,
                RIGHT_HAND,
                InventoryKey::from(TEMP_ATTACHMENT),
                Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
            )
            .build();
            world.objects.push(object.clone());
            let _sent = sim.send_object_update(&[object], REAL_TIME_DILATION, now);
            local_id
        }));
        harness.step_until("the temp attachment to be mirrored", |app| {
            let objects = app.world().resource::<ObjectState>();
            is_temp_attachment(objects, ObjectKey::from(TEMP_ATTACHMENT)).then_some(())
        })?;
        Ok(local_id)
    }

    /// The whole surface in one session: a collar restrains the viewer, is
    /// answered, is heard by a `@notify` subscriber, is refused an answer it
    /// cannot honestly give, and finally lets go.
    ///
    /// One test rather than six because each of these costs a login, and
    /// because the *order* is itself the thing worth proving: a real device
    /// handshakes, subscribes, restrains and releases over one session, and a
    /// seam that only works from a clean state would pass six isolated tests.
    #[test]
    fn a_collar_commands_the_viewer_and_is_answered() -> Result<(), TestError> {
        let mut harness = Harness::start(true)?;
        let agent = harness.logged_in_agent()?;
        let mut server_events = agent.events();
        harness.wait_until_in_world()?;

        // 1. The handshake. Every RLV device opens with it, and a viewer that
        //    does not answer is one every device concludes is not RLV at all.
        owner_say(&harness, &agent, &format!("@version={REPLY_CHANNEL}"))?;
        let version = harness.wait_for_server_event(
            "the @version answer shouted back",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message,
                    channel,
                    chat_type,
                } if *channel == ChatChannel(REPLY_CHANNEL) => Some((message.clone(), *chat_type)),
                _ => None,
            },
        )?;
        assert!(
            version.0.contains("RestrainedLife viewer"),
            "the handshake should name the viewer: {version:?}"
        );
        // The reference shouts its replies (`RlvUtil::sendChatReply` sends
        // `CHAT_TYPE_SHOUT`) so the answer carries the full 100 m.
        assert_eq!(version.1, ChatType::Shout);

        // 2. The line the viewer took never reached the chat surfaces. It did
        //    arrive on the wire — the recorded event proves the grid really
        //    sent it — and the one predicate every display surface asks says to
        //    swallow it.
        let settings = harness.app.world().resource::<ViewerSettings>();
        let arrived = harness
            .app
            .world()
            .resource::<Recorded>()
            .events
            .iter()
            .filter_map(|event| match event {
                SlSessionEvent::ChatReceived(chat) if chat.message.starts_with('@') => {
                    Some(chat.clone())
                }
                _ => None,
            })
            .next_back()
            .ok_or("the owner-say never arrived as a ChatReceived")?;
        assert_eq!(arrived.chat_type, ChatType::Owner);
        assert!(swallows_owner_say(
            Some(settings),
            None,
            arrived.source,
            arrived.chat_type,
            &arrived.message
        ));

        // 3. A subscription, then a restriction: the subscriber is told, and
        //    the state machine holds what it was told about.
        owner_say(&harness, &agent, &format!("@notify:{REPLY_CHANNEL}=n"))?;
        owner_say(&harness, &agent, "@fly=n,detach=n")?;
        harness.step_until("the restrictions to be held", |app| {
            let session = app.world().resource::<RlvSession>();
            (session.state().has_behaviour(RlvBehaviour::Fly)
                && session
                    .state()
                    .has_behaviour_from(COLLAR, RlvBehaviour::Detach, ""))
            .then_some(())
        })?;
        // Attributed to the collar, which is what makes taking it off lift
        // exactly what it held.
        assert!(
            harness
                .session()
                .state()
                .restricting_objects()
                .any(|object| object == COLLAR)
        );
        harness.wait_for_server_event(
            "the @notify report of @fly=n",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message, channel, ..
                } if *channel == ChatChannel(REPLY_CHANNEL) && message == "/fly=n" => Some(()),
                _ => None,
            },
        )?;

        // 4. `@getstatus` reads nothing outside the state machine, so it is
        //    answered in full — with the restrictions step 3 just added.
        owner_say(&harness, &agent, &format!("@getstatus={REPLY_CHANNEL}"))?;
        let status = harness.wait_for_server_event(
            "the @getstatus answer",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message, channel, ..
                } if *channel == ChatChannel(REPLY_CHANNEL) && message.contains("fly") => {
                    Some(message.clone())
                }
                _ => None,
            },
        )?;
        assert!(status.contains("/fly"), "{status:?}");
        assert!(status.contains("/detach"), "{status:?}");

        // 5. A query that reads the avatar is answered from what it wears: one
        //    digit per attachment point, `1` where something is worn.
        owner_say(&harness, &agent, &format!("@getattach={REPLY_CHANNEL}"))?;
        let worn = harness.wait_for_server_event(
            "the @getattach answer",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message, channel, ..
                } if *channel == ChatChannel(REPLY_CHANNEL)
                    && !message.is_empty()
                    && message.chars().all(|digit| matches!(digit, '0' | '1')) =>
                {
                    Some(message.clone())
                }
                _ => None,
            },
        )?;
        assert!(worn.len() > 30, "{worn:?}");

        // 6. Letting go. `@fly=y` lifts what the collar held, and the
        //    subscriber hears that too — the whole point of `@notify` being on
        //    the command path rather than on each enforcement family.
        owner_say(&harness, &agent, "@fly=y")?;
        harness.step_until("the restriction to be lifted", |app| {
            (!app
                .world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly))
            .then_some(())
        })?;
        harness.wait_for_server_event(
            "the @notify report of @fly=y",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message, channel, ..
                } if *channel == ChatChannel(REPLY_CHANNEL) && message == "/fly=y" => Some(()),
                _ => None,
            },
        )?;

        // 7. A line typed into the RLVa console runs as an object's does, with
        //    the agent as the issuer: what it restricts is the agent's own,
        //    and its query — which reads the issuer's restrictions — is
        //    answered on the wire, as the reference's `sendChatReply` shouts
        //    it, and in the console.
        harness
            .app
            .world_mut()
            .resource_mut::<RlvConsoleQueue>()
            .push(format!("@fly=n,getstatus={REPLY_CHANNEL}"));
        let typed = harness.wait_for_server_event(
            "the typed @getstatus answer",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message,
                    channel,
                    chat_type,
                } if *channel == ChatChannel(REPLY_CHANNEL) && message == "/fly" => {
                    Some((message.clone(), *chat_type))
                }
                _ => None,
            },
        )?;
        assert_eq!(typed.1, ChatType::Shout);
        assert!(
            harness.session().state().has_behaviour_from(
                agent.agent_id().uuid(),
                RlvBehaviour::Fly,
                ""
            ),
            "the typed restriction is the agent's"
        );
        assert!(
            harness
                .session()
                .console()
                .iter()
                .any(|line| line.kind == RlvConsoleKind::Reply
                    && line.text == format!("{REPLY_CHANNEL}: {}", typed.0)),
            "the answer is shown in the console too"
        );

        // 8. Nothing told the user their switch moved, because it did not. A
        //    session that logs in with RLV already on must not be greeted by a
        //    card saying it was just turned on.
        assert_eq!(
            harness.app.world().resource::<Recorded>().notifications,
            Vec::<&'static str>::new()
        );
        Ok(())
    }

    /// With the master switch off the very same line does nothing: it is not
    /// applied, nothing is shouted back, and it is *not* swallowed — seeing an
    /// object try to restrain a viewer that does not obey RLV is the point of
    /// leaving it in the chat.
    ///
    /// Then the switch is flipped **on mid-session**, which is what makes this
    /// a test of the gate rather than of an absent intake: the line said while
    /// it was off stays unheard (an object cannot bank commands against a
    /// switch it hopes will move), and the very next line is obeyed.
    ///
    /// And flipped back **off**, which releases everything — the state the
    /// reference reaches by restarting, since a restart is what its own switch
    /// demands. Both moves tell the user, because both leave them somewhere
    /// they will otherwise meet as a bug.
    #[test]
    fn the_master_switch_is_what_decides() -> Result<(), TestError> {
        let mut harness = Harness::start(false)?;
        let agent = harness.logged_in_agent()?;
        let mut server_events = agent.events();
        harness.wait_until_in_world()?;

        // 1. Off: the line arrives and nothing comes of it.
        owner_say(&harness, &agent, &format!("@fly=n,version={REPLY_CHANNEL}"))?;
        // Wait for the line to have arrived, so "nothing happened" is a
        // statement about a message the viewer really received.
        harness.step_until("the owner-say to arrive", |app| {
            app.world()
                .resource::<Recorded>()
                .events
                .iter()
                .any(|event| {
                    matches!(event, SlSessionEvent::ChatReceived(chat)
                        if chat.message.starts_with('@'))
                })
                .then_some(())
        })?;
        harness.settle();

        assert!(
            !harness.session().state().has_behaviour(RlvBehaviour::Fly),
            "a switched-off viewer must not be restrained"
        );
        assert_eq!(harness.session().state().restricting_objects().count(), 0);
        // The chat surfaces show it, because the viewer did not take it.
        let settings = harness.app.world().resource::<ViewerSettings>();
        assert!(!swallows_owner_say(
            Some(settings),
            None,
            ChatSource::Object(ObjectKey::from(COLLAR)),
            ChatType::Owner,
            "@fly=n"
        ));
        assert_eq!(drain_reply_channel(&mut server_events), None);
        assert_eq!(
            harness.app.world().resource::<Recorded>().notifications,
            Vec::<&'static str>::new(),
            "logging in with RLV off is not a toggle"
        );

        // 2. On: the user is told why devices worn before now may not work, and
        //    the line said while it was off is not banked and replayed.
        harness.set_rlv(true);
        assert!(
            !harness.session().state().has_behaviour(RlvBehaviour::Fly),
            "a line said while the switch was off must not be replayed when it moves"
        );
        assert_eq!(
            harness.app.world().resource::<Recorded>().notifications,
            vec![NOTIFY_TOGGLED_ON]
        );

        // 3. The next line *is* obeyed and answered, which is what proves the
        //    intake was running all along and the gate is what refused step 1.
        owner_say(&harness, &agent, &format!("@fly=n,version={REPLY_CHANNEL}"))?;
        harness.step_until("the restriction to be held once RLV is on", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly)
                .then_some(())
        })?;
        harness.wait_for_server_event(
            "the @version answer, now that RLV is on",
            &mut server_events,
            |event| match event {
                ServerEvent::Chat {
                    message, channel, ..
                } if *channel == ChatChannel(REPLY_CHANNEL)
                    && message.contains("RestrainedLife viewer") =>
                {
                    Some(())
                }
                _ => None,
            },
        )?;

        // 4. Off again: **off means off**. Every restriction the collar had
        //    placed is released, not merely un-enforced — the reference reaches
        //    exactly this state by restarting, and leaving them held would
        //    invent one it cannot: restrained, with the windows that could show
        //    it greyed out because RLV is off.
        harness.set_rlv(false);
        assert!(
            !harness.session().state().has_behaviour(RlvBehaviour::Fly),
            "turning RLV off must release what it was holding"
        );
        assert_eq!(harness.session().state().restricting_objects().count(), 0);
        assert_eq!(
            harness.app.world().resource::<Recorded>().notifications,
            vec![NOTIFY_TOGGLED_ON, NOTIFY_TOGGLED_OFF]
        );
        Ok(())
    }

    /// The **one** speaker the reference's admission test can exclude: a
    /// temporary attachment while `RLVaEnableTemporaryAttachments` is off.
    ///
    /// The grid attaches a prim to the agent's avatar with its `AttachItemID`
    /// naming *itself* — which is exactly what a simulator sends for something
    /// `llAttachToAvatarTemp` rezzed, and the only thing that tells a temporary
    /// attachment from a worn one. Both directions of the flag are driven, and
    /// a second speaker that is *not* a temp attachment is driven alongside it
    /// in the refusing state: the or-chain's whole point is that everything
    /// else stays admitted, and a viewer that inverted it would refuse every
    /// ordinary collar while looking, from one assertion, entirely correct.
    #[test]
    fn only_a_temporary_attachment_can_be_refused_the_gate() -> Result<(), TestError> {
        let mut harness = Harness::start(true)?;
        let agent = harness.logged_in_agent()?;
        harness.wait_until_in_world()?;

        let _local_id = attach_temp(&mut harness, &agent)?;

        // 1. The roster's default is the reference's: temp attachments are
        //    obeyed, so it restrains like anything else.
        owner_say_from(&harness, &agent, TEMP_ATTACHMENT, "@fly=n")?;
        harness.step_until("the temp attachment's restriction", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly)
                .then_some(())
        })?;
        owner_say_from(&harness, &agent, TEMP_ATTACHMENT, "@clear")?;
        harness.step_until("the temp attachment to let go", |app| {
            (app.world()
                .resource::<RlvSession>()
                .state()
                .restricting_objects()
                .count()
                == 0)
                .then_some(())
        })?;

        // 2. Refused. The line is neither obeyed nor swallowed — and those are
        //    the same test, so a refused line is one the chat surfaces show.
        harness.set_rlv_flag(SETTING_ENABLE_TEMP_ATTACH, false);
        owner_say_from(&harness, &agent, TEMP_ATTACHMENT, "@detach=n")?;
        harness.settle();
        assert_eq!(
            harness.session().state().restricting_objects().count(),
            0,
            "a refused temporary attachment must not restrain the viewer"
        );
        {
            let world = harness.app.world();
            assert!(!swallows_owner_say(
                Some(world.resource::<ViewerSettings>()),
                Some(world.resource::<ObjectState>()),
                ChatSource::Object(ObjectKey::from(TEMP_ATTACHMENT)),
                ChatType::Owner,
                "@detach=n"
            ));
        }

        // 3. And in that same state an ordinary speaker is untouched. The
        //    collar has never been streamed as an object, which is the
        //    reference's `(!chatter)` clause: not evidence of anything, so
        //    admitted.
        owner_say(&harness, &agent, "@fly=n")?;
        harness.step_until("the ordinary speaker to still be obeyed", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly)
                .then_some(())
        })?;
        assert!(
            harness
                .session()
                .state()
                .has_behaviour_from(COLLAR, RlvBehaviour::Fly, ""),
            "the restriction must be the collar's, not the refused attachment's"
        );
        Ok(())
    }

    /// The name the experience report and the attachment report give the
    /// temporary attachment.
    const TEMP_NAME: &str = "Experience Cuffs";

    /// Report over UDP that `experience` attached the object called `name`
    /// to the agent — the `ExperienceEvent` a region sends after an
    /// experience's `llAttachToAvatarTemp`.
    fn report_attach(
        harness: &Harness,
        agent: &sl_fake_grid::FakeAgent,
        experience: sl_client_bevy::ExperienceKey,
        name: &str,
    ) -> Result<(), TestError> {
        let event = sl_proto::ExperienceEvent {
            experience_id: experience,
            owner_id: agent.agent_id().uuid(),
            permission: Some(sl_proto::ExperienceEventPermission::Attach),
            is_attachment: true,
            object_name: name.to_owned(),
            parcel_name: "Fake Parcel".to_owned(),
        };
        harness
            .runtime
            .block_on(agent.with_sim(|sim| sim.send_experience_event(&event, agent.now())))?;
        Ok(())
    }

    /// An experience the user has not approved attaches something, and the
    /// viewer stops obeying it — the blocked-object list end to end.
    ///
    /// The experience report travels over UDP and the experience's rating
    /// comes from the grid's `GetExperienceInfo` (its General-rated stranger
    /// experience, below the reference's default Moderate threshold); the
    /// viewer then asks for the `AttachmentResources` report over the real
    /// capability. The one stand-in is that report's **content**: the fake
    /// grid lists only attachments running a script, and a script can only be
    /// put in a prim through a scenario, so the answer that names the
    /// temporary attachment is written into the app beside the grid's own.
    ///
    /// Then: what it said before it was named is cleared, its next commands
    /// are refused while a collar's are obeyed, its `@clear` still passes, an
    /// approved (Moderate) experience's attachment is not blocked, and the
    /// block goes when the attachment comes off.
    #[test]
    fn an_unapproved_experiences_attachment_is_not_obeyed() -> Result<(), TestError> {
        let mut harness = Harness::start(true)?;
        let agent = harness.logged_in_agent()?;
        harness.wait_until_in_world()?;
        let local_id = attach_temp(&mut harness, &agent)?;

        // It speaks before the region has said who attached it.
        owner_say_from(&harness, &agent, TEMP_ATTACHMENT, "@fly=n")?;
        harness.step_until("the temp attachment's restriction", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly)
                .then_some(())
        })?;

        // 1. An unapproved experience attached it: the name is blocked, and
        //    the viewer asks the grid for the attachment report.
        report_attach(
            &harness,
            &agent,
            sl_fake_grid::experiences::stranger_experience(),
            TEMP_NAME,
        )?;
        harness.step_until("the name to be blocked", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .blocked_objects()
                .has_unresolved()
                .then_some(())
        })?;
        harness.step_until("the grid's attachment report", |app| {
            app.world()
                .resource::<Recorded>()
                .events
                .iter()
                .any(|event| matches!(event, SlSessionEvent::AttachmentResources(_)))
                .then_some(())
        })?;

        // 2. The report names it: it is cleared and blocked.
        let report = sl_proto::AttachmentResourcesReport {
            attachments: vec![sl_proto::AttachmentLocation {
                location: "ATTACH_RHAND".to_owned(),
                objects: vec![sl_proto::ScriptedObjectInfo {
                    id: TEMP_ATTACHMENT,
                    name: TEMP_NAME.to_owned(),
                    ..sl_proto::ScriptedObjectInfo::default()
                }],
            }],
            ..sl_proto::AttachmentResourcesReport::default()
        };
        harness
            .app
            .world_mut()
            .write_message(SlEvent(SlSessionEvent::AttachmentResources(Box::new(
                report,
            ))));
        harness.step_until("the temp attachment to be blocked and cleared", |app| {
            let state = app.world().resource::<RlvSession>().state();
            (state.blocked_objects().is_blocked(TEMP_ATTACHMENT)
                && !state.has_behaviour(RlvBehaviour::Fly))
            .then_some(())
        })?;

        // 3. Refused from now on, and the console says why; a collar is not.
        owner_say_from(&harness, &agent, TEMP_ATTACHMENT, "@tplm=n")?;
        owner_say(&harness, &agent, "@fly=n")?;
        harness.step_until("the collar to be obeyed", |app| {
            app.world()
                .resource::<RlvSession>()
                .state()
                .has_behaviour(RlvBehaviour::Fly)
                .then_some(())
        })?;
        harness.settle();
        assert!(
            !harness.session().state().has_behaviour(RlvBehaviour::Tplm),
            "a blocked object must not restrain the viewer"
        );
        assert!(
            harness
                .session()
                .console()
                .iter()
                .any(|line| line.kind == RlvConsoleKind::Error
                    && line.text.contains("tplm=n (blocked object)")),
            "the refusal is echoed under RestrainedLoveDebug"
        );

        // 4. An approved experience's attachment is not blocked.
        let approved = sl_fake_grid::experiences::catalogue()
            .into_iter()
            .find(|info| info.maturity == 21)
            .ok_or("the catalogue holds no Moderate experience")?;
        report_attach(&harness, &agent, approved.public_id, "Approved Hat")?;
        harness.step_until("the approved experience's rating", |app| {
            app.world()
                .resource::<Recorded>()
                .events
                .iter()
                .any(|event| {
                    matches!(event, SlSessionEvent::ExperienceInfo(infos)
                        if infos.iter().any(|info| info.public_id == approved.public_id))
                })
                .then_some(())
        })?;
        harness.settle();
        assert!(
            !harness.session().state().blocked_objects().has_unresolved(),
            "an approved experience's attachment must not be blocked"
        );

        // 5. It comes off, and the block goes with it. The expiry pass must
        //    have seen it present first, or its absence reads as "not
        //    streamed yet" and is given ten minutes.
        harness.step_until("the expiry pass to have seen the blocked object", |app| {
            app.world()
                .resource::<RlvObjectWatch>()
                .get(TEMP_ATTACHMENT)
                .is_some_and(|watch| watch.resolved)
                .then_some(())
        })?;
        harness.runtime.block_on(agent.with_world(|world, sim| {
            let _removed = world.objects.remove(local_id);
            let _sent = sim.send_kill_object(&[local_id], agent.now());
        }));
        harness.step_until("the block to be lifted with the attachment", |app| {
            (!app
                .world()
                .resource::<RlvSession>()
                .state()
                .blocked_objects()
                .is_blocked(TEMP_ATTACHMENT))
            .then_some(())
        })?;
        Ok(())
    }
}
