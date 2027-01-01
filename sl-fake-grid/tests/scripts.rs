//! Scripts run on the fake grid: the catalogue's scripted box runs its script
//! from the start, answers a line said on its channel, stops and starts with
//! the viewer's Running checkbox, restarts on a reset, survives a script that
//! throws, and takes its object out of the region with `llDie`; a script
//! keeps what it holds through a region restart and through a take and a rez;
//! an experience once accepted is granted to its every script, refused where
//! its standing stops it, and a question refused or left unanswered is
//! answered as Second Life answers it; and a region's `[OSSL]` settings gate
//! a function to gods; and a viewer's edits and contents changes raise
//! `changed` as each grid raises it; and a call holds its script as long as
//! its grid's does — each step driven by a real client, the region ticked one
//! step at a time.

#[cfg(test)]
mod test {
    use std::time::Duration;

    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_tokio::{
        Client, Command, Event, LiveSession, LoginParams, LoginRequest, StartLocation,
    };
    use sl_fake_grid::fixtures::catalogue::{ECHO_SCRIPT_CHANNEL, echo_script_item, entry};
    use sl_fake_grid::{
        AccountConfig, FakeGrid, FakeGridBuilder, HeartbeatConfig, ImitatedGrid, RegionConfig,
    };
    use sl_proto::{ChatType, ServerEvent};
    use sl_types::chat::ChatChannel;
    use tokio::sync::{broadcast, mpsc};

    type TestError = Box<dyn core::error::Error>;

    /// How long any single wait in these tests may take.
    const WAIT: Duration = Duration::from_secs(20);

    /// How long to listen for something that must not arrive.
    const QUIET: Duration = Duration::from_millis(500);

    /// The stock region's name.
    const REGION: &str = "Fake Region";

    /// What the client is told that these tests watch for.
    #[derive(Debug)]
    enum Seen {
        /// A line of chat.
        Chat(ChatType, String),
        /// A script's run state.
        Running(bool),
        /// An object left the client's view.
        Removed(sl_proto::RegionLocalObjectId),
        /// An object came into it.
        Added(sl_proto::RegionLocalObjectId),
        /// An avatar came into it: its local id and its name-values.
        AddedAvatar(sl_proto::RegionLocalObjectId, String),
        /// An object item was filed in the agent's inventory.
        Filed(Box<sl_client_tokio::InventoryItem>),
        /// A script asked for permissions.
        Question(Box<sl_proto::ScriptPermissionRequest>),
        /// A sit was answered: the seat's position and turn as stated.
        Sat(sl_types::lsl::Vector, sl_types::lsl::Rotation),
        /// An object the client already had was sent again.
        Updated(Box<sl_client_tokio::Object>),
        /// A script pointed the agent at a place.
        Pointed(Box<sl_proto::ScriptTeleportRequest>),
        /// An alert's text.
        Alert(String),
        /// A balance reply.
        Money(Box<sl_proto::MoneyBalance>),
        /// The music stream of a parcel the client was sent.
        Music(Option<String>),
        /// A message of the object-update stream: its form and the objects
        /// it named.
        Stream(
            sl_proto::ObjectUpdateForm,
            Vec<sl_proto::RegionLocalObjectId>,
        ),
        /// What the agent's scripted attachments use.
        Resources(Box<sl_proto::AttachmentResourcesReport>),
        /// A teleport started, with its flags.
        TeleportStarted(u32),
        /// A teleport within the region ended: its flags and where it landed.
        TeleportLocal(u32, sl_types::map::RegionCoordinates),
        /// A teleport failed, with its reason.
        TeleportFailed(String),
        /// A patch of the region's land.
        Land(Box<sl_proto::TerrainPatch>),
        /// The region's record, with its water line.
        Water(f32),
        /// A profile.
        Profile(Box<sl_proto::AvatarProperties>),
    }

    /// A logged-in client in a stepped catalogue region.
    struct Scene {
        /// The grid.
        grid: FakeGrid,
        /// The client's commands.
        commands: mpsc::Sender<Command>,
        /// What the client was told, filtered.
        seen: mpsc::UnboundedReceiver<Seen>,
        /// What the session received from the client.
        server: broadcast::Receiver<ServerEvent>,
        /// The client's run loop.
        run: tokio::task::JoinHandle<Result<(), sl_client_tokio::Error>>,
        /// The forwarder that filters what the client was told.
        forward: tokio::task::JoinHandle<()>,
        /// The agent's session on the grid.
        agent: sl_fake_grid::FakeAgent,
        /// The client's circuit, which its object ids are scoped to.
        circuit: sl_client_tokio::CircuitId,
    }

    /// A grid imitating `imitated`, its one region the catalogue under a
    /// stepped heartbeat, and a client logged into it and arrived.
    async fn scene(imitated: ImitatedGrid) -> Result<Scene, TestError> {
        scene_of(imitated, sl_fake_grid::catalogue()).await
    }

    /// A grid imitating `imitated`, its one region `fixture` under a stepped
    /// heartbeat, and a client logged into it and arrived.
    async fn scene_of(
        imitated: ImitatedGrid,
        fixture: sl_fake_grid::RegionFixture,
    ) -> Result<Scene, TestError> {
        scene_stepped(imitated, fixture, Duration::from_millis(100)).await
    }

    /// A grid imitating `imitated`, its one region `fixture` under a
    /// heartbeat stepped by hand in steps of `step`, and a client logged into
    /// it and arrived.
    async fn scene_stepped(
        imitated: ImitatedGrid,
        fixture: sl_fake_grid::RegionFixture,
        step: Duration,
    ) -> Result<Scene, TestError> {
        scene_with(
            imitated,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(step),
                ..RegionConfig::default()
            },
            AccountConfig::new("Test", "User", "password"),
        )
        .await
    }

    /// A grid imitating `imitated`, its one region `fixture` configured as
    /// `config` (whose heartbeat must be stepped), and a client logged into it
    /// as `account` and arrived.
    async fn scene_with(
        imitated: ImitatedGrid,
        fixture: sl_fake_grid::RegionFixture,
        config: RegionConfig,
        account: AccountConfig,
    ) -> Result<Scene, TestError> {
        scene_beside(imitated, fixture, config, account, Vec::new()).await
    }

    /// As [`scene_with`], the grid also holding the regions `others`.
    async fn scene_beside(
        imitated: ImitatedGrid,
        fixture: sl_fake_grid::RegionFixture,
        config: RegionConfig,
        account: AccountConfig,
        others: Vec<RegionConfig>,
    ) -> Result<Scene, TestError> {
        scene_grouped(imitated, fixture, config, account, others, Vec::new()).await
    }

    /// As [`scene_beside`], the grid also holding the groups `groups`.
    async fn scene_grouped(
        imitated: ImitatedGrid,
        fixture: sl_fake_grid::RegionFixture,
        config: RegionConfig,
        account: AccountConfig,
        others: Vec<RegionConfig>,
        groups: Vec<sl_fake_grid::GroupConfig>,
    ) -> Result<Scene, TestError> {
        let region = fixture.into_region(config);
        let mut builder = FakeGridBuilder::new()
            .imitates(imitated)
            .account(account)
            .region(region);
        for other in others {
            builder = builder.region(other);
        }
        for group in groups {
            builder = builder.group(group);
        }
        let grid = builder.start().await?;
        let mut logins = grid.logins();
        let client = Client::connect(LoginParams {
            login_uri: grid.login_uri(),
            request: LoginRequest::new(
                "Test",
                "User",
                "password",
                StartLocation::Last,
                "sl-fake-grid-scripts",
                "0.0",
            ),
        })
        .await?;
        let circuit = client.root_circuit_id().ok_or("no root circuit")?;
        // A scripted avatar the region holds logs in too: the session is the
        // client's own.
        let own = client.agent_id();
        let notice = tokio::time::timeout(WAIT, async {
            loop {
                let notice = logins.recv().await?;
                if Some(notice.agent_id) == own {
                    return Ok::<_, broadcast::error::RecvError>(notice);
                }
            }
        })
        .await??;
        let agent = grid.agent(&notice).await.ok_or("no live session")?;
        let mut server = agent.events();
        let LiveSession {
            events: mut event_rx,
            commands: command_tx,
            diagnostics: _diag_rx,
            run,
            ..
        } = LiveSession::spawn(client);
        // Forward only what the tests watch.
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let forward = tokio::spawn(async move {
            while let Some(event) = event_rx.recv().await {
                let seen = match event {
                    Event::ChatReceived(chat) => Seen::Chat(chat.chat_type, chat.message),
                    Event::ScriptRunning { running, .. } => Seen::Running(running),
                    Event::ObjectRemoved { local_id, .. } => Seen::Removed(local_id.id()),
                    Event::ObjectAdded(object) if object.pcode == sl_proto::pcode::AVATAR => {
                        Seen::AddedAvatar(object.local_id, object.name_value.clone())
                    }
                    Event::ObjectAdded(object) => Seen::Added(object.local_id),
                    Event::ObjectUpdated(object) => Seen::Updated(object),
                    Event::SitResult {
                        sit_position,
                        sit_rotation,
                        ..
                    } => Seen::Sat(sit_position, sit_rotation),
                    Event::ScriptPermissionRequest(question) => Seen::Question(question),
                    Event::ScriptTeleport(request) => Seen::Pointed(request),
                    Event::AlertMessage { message, .. } => Seen::Alert(message),
                    Event::MoneyBalance(balance) => Seen::Money(Box::new(balance)),
                    Event::ParcelProperties(parcel) => {
                        Seen::Music(parcel.music_url.as_ref().map(ToString::to_string))
                    }
                    Event::AttachmentResources(report) => Seen::Resources(report),
                    Event::TeleportStarted { flags } => Seen::TeleportStarted(flags.0),
                    Event::TeleportLocal {
                        position, flags, ..
                    } => Seen::TeleportLocal(flags.0, position),
                    Event::TeleportFailed { reason, .. } => Seen::TeleportFailed(reason),
                    Event::AvatarProperties(profile) => Seen::Profile(profile),
                    Event::TerrainPatch(patch)
                        if patch.layer == sl_proto::TerrainLayerType::Land =>
                    {
                        Seen::Land(patch)
                    }
                    Event::RegionLimits(limits) => Seen::Water(limits.water_height),
                    Event::ObjectStreamBatch(batch) => Seen::Stream(
                        batch.form,
                        batch.entries.iter().map(|entry| entry.local_id).collect(),
                    ),
                    Event::InventoryItemCreated { item, .. }
                        if i32::from(item.item_type) == sl_proto::AssetType::Object.to_code() =>
                    {
                        Seen::Filed(Box::new(item))
                    }
                    Event::InventoryBulkUpdate { items, .. } => {
                        let Some(item) = items.into_iter().find(|item| {
                            i32::from(item.item_type) == sl_proto::AssetType::Object.to_code()
                        }) else {
                            continue;
                        };
                        Seen::Filed(Box::new(item))
                    }
                    _other => continue,
                };
                if seen_tx.send(seen).is_err() {
                    break;
                }
            }
        });
        tokio::time::timeout(WAIT, async {
            loop {
                if matches!(server.recv().await?, ServerEvent::AgentArrived) {
                    return Ok::<(), broadcast::error::RecvError>(());
                }
            }
        })
        .await??;
        Ok(Scene {
            grid,
            commands: command_tx,
            seen,
            server,
            run,
            forward,
            agent,
            circuit,
        })
    }

    impl Scene {
        /// Sends `command` and waits until the session has taken the event
        /// `taken` recognises: what the region does next tick then follows it.
        async fn send(
            &mut self,
            command: Command,
            taken: impl Fn(&ServerEvent) -> bool + Send + Sync,
        ) -> Result<(), TestError> {
            let sent = format!("{command:?}");
            self.commands.send(command).await?;
            tokio::time::timeout(WAIT, async {
                loop {
                    if taken(&self.server.recv().await?) {
                        return Ok::<(), broadcast::error::RecvError>(());
                    }
                }
            })
            .await
            .map_err(|_elapsed| format!("the session never took {sent}"))??;
            Ok(())
        }

        /// Shouts `message` on the scripted box's channel; the row stands some
        /// 80 m from the arrival point, inside a shout's reach.
        async fn shout(&mut self, message: &str) -> Result<(), TestError> {
            self.send(
                Command::Chat {
                    message: message.to_owned(),
                    chat_type: ChatType::Shout,
                    channel: ChatChannel(ECHO_SCRIPT_CHANNEL),
                },
                |event| matches!(event, ServerEvent::Chat { message: said, .. } if said == message),
            )
            .await
        }

        /// Runs `ticks` ticks of the region.
        async fn tick(&self, ticks: u32) -> Result<(), TestError> {
            for _ in 0..ticks {
                let _tick = self.grid.advance_one_tick(REGION).await?;
            }
            Ok(())
        }

        /// The next thing seen that `wanted` picks, skipping the rest.
        async fn next<T: Send>(
            &mut self,
            what: &str,
            wanted: impl Fn(Seen) -> Option<T> + Send + Sync,
        ) -> Result<T, TestError> {
            let found = tokio::time::timeout(WAIT, async {
                while let Some(seen) = self.seen.recv().await {
                    if let Some(found) = wanted(seen) {
                        return Some(found);
                    }
                }
                None
            })
            .await
            .map_err(|_elapsed| format!("the client was never told {what}"))?;
            Ok(found.ok_or("the client stopped")?)
        }

        /// The next echo the client is told, or `None` when none comes.
        async fn echo(&mut self) -> Option<String> {
            tokio::time::timeout(QUIET, async {
                while let Some(seen) = self.seen.recv().await {
                    if let Seen::Chat(_, message) = seen
                        && message.starts_with("Echo: ")
                    {
                        return Some(message);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten()
        }

        /// Whether the scripted box's script reads as running, as the
        /// viewer's Contents floater asks it.
        async fn running(&mut self) -> Result<bool, TestError> {
            let (object_id, item_id) = script()?;
            self.commands
                .send(Command::RequestScriptRunning { object_id, item_id })
                .await?;
            self.next("a script's run state", |seen| match seen {
                Seen::Running(running) => Some(running),
                _other => None,
            })
            .await
        }

        /// The next line the client is told that starts with `prefix`.
        async fn line(&mut self, prefix: &str) -> Result<String, TestError> {
            self.next(prefix, |seen| match seen {
                Seen::Chat(_, message) if message.starts_with(prefix) => Some(message),
                _other => None,
            })
            .await
        }

        /// Shouts on channel 7, ticks, and returns the box's answer.
        async fn count(&mut self, message: &str) -> Result<String, TestError> {
            self.shout(message).await?;
            self.tick(2).await?;
            self.line("heard ").await
        }

        /// Says `name` on channel 7 and waits for the question it raises.
        async fn ask(
            &mut self,
            name: &str,
        ) -> Result<sl_proto::ScriptPermissionRequest, TestError> {
            self.shout(name).await?;
            self.tick(2).await?;
            let question = self
                .next("an experience's question", |seen| match seen {
                    Seen::Question(question) => Some(question),
                    _other => None,
                })
                .await?;
            Ok(*question)
        }

        /// Answers `question` with `permissions`, and waits for the session
        /// to take the answer.
        async fn answer(
            &mut self,
            question: &sl_proto::ScriptPermissionRequest,
            permissions: sl_types::lsl::ScriptPermissions,
        ) -> Result<(), TestError> {
            self.send(
                Command::AnswerScriptPermissions {
                    task_id: question.task_id,
                    item_id: question.item_id,
                    permissions,
                    experience_id: question.experience_id,
                },
                |event| matches!(event, ServerEvent::ScriptPermissionAnswer { .. }),
            )
            .await
        }

        /// Asks to sit on [`SEAT`] and returns what the response states, with
        /// the avatar's own update that follows: its parent and position.
        async fn sit(
            &mut self,
        ) -> Result<
            (
                sl_types::lsl::Vector,
                sl_proto::RegionLocalObjectId,
                sl_types::lsl::Vector,
            ),
            TestError,
        > {
            self.commands
                .send(Command::Sit {
                    target: seat_key(),
                    offset: at(0.0, 0.0, 0.0),
                })
                .await?;
            let stated = self
                .next("the sit response", |seen| match seen {
                    Seen::Sat(position, _rotation) => Some(position),
                    _other => None,
                })
                .await?;
            let (parent, offset) = self.own_avatar().await?;
            Ok((stated, parent, offset))
        }

        /// The next update of the client's own avatar: its parent and
        /// position.
        async fn own_avatar(
            &mut self,
        ) -> Result<(sl_proto::RegionLocalObjectId, sl_types::lsl::Vector), TestError> {
            let me = self.agent.agent_id().uuid();
            self.next("the avatar's own update", |seen| match seen {
                Seen::Updated(object) if object.full_id.uuid() == me => {
                    Some((object.parent_id, object.motion.position.clone()))
                }
                _other => None,
            })
            .await
        }

        /// Says `message` on channel 7.
        async fn say_seven(&mut self, message: &str) -> Result<(), TestError> {
            self.shout(message).await
        }

        /// The next `count` lines of the worn object's.
        async fn lines(&mut self, count: usize) -> Result<Vec<String>, TestError> {
            let mut lines = Vec::with_capacity(count);
            for _ in 0..count {
                let line = self
                    .next("a line of the worn object's", |seen| match seen {
                        Seen::Chat(_, message)
                            if message.starts_with("changed ")
                                || message.starts_with("attach ") =>
                        {
                            Some(message)
                        }
                        _other => None,
                    })
                    .await
                    .map_err(|error| format!("{error}, after {lines:?}"))?;
                lines.push(line);
            }
            Ok(lines)
        }

        /// Presses on the prim `local_id`, and waits for the session to take it.
        async fn press(
            &mut self,
            local_id: sl_proto::RegionLocalObjectId,
        ) -> Result<(), TestError> {
            let target = sl_client_tokio::ScopedObjectId::new(self.circuit, local_id);
            self.send(
                Command::GrabObject {
                    local_id: target,
                    grab_offset: OFFSET,
                    surface: None,
                },
                |event| matches!(event, ServerEvent::ObjectGrabbed(_)),
            )
            .await
        }

        /// Releases the prim `local_id`, and waits for the session to take it.
        async fn release(
            &mut self,
            local_id: sl_proto::RegionLocalObjectId,
        ) -> Result<(), TestError> {
            let target = sl_client_tokio::ScopedObjectId::new(self.circuit, local_id);
            self.send(
                Command::DegrabObject {
                    local_id: target,
                    surface: None,
                },
                |event| matches!(event, ServerEvent::ObjectReleased(_)),
            )
            .await
        }

        /// Every touch line said until the region falls quiet.
        async fn touch_lines(&mut self) -> Vec<String> {
            let mut lines = Vec::new();
            while let Ok(Some(seen)) = tokio::time::timeout(QUIET, self.seen.recv()).await {
                if let Seen::Chat(_, message) = seen
                    && ["start ", "touch ", "end"]
                        .iter()
                        .any(|prefix| message.starts_with(prefix))
                {
                    lines.push(message);
                }
            }
            lines
        }

        /// Sends `command`, which the session takes as the event `taken`
        /// picks, ticks twice, and returns everything said after.
        async fn edit(
            &mut self,
            command: Command,
            taken: impl Fn(&ServerEvent) -> bool + Send + Sync,
        ) -> Result<Vec<String>, TestError> {
            self.send(command, taken).await?;
            self.tick(2).await?;
            Ok(said_lines(self).await)
        }

        /// Moves, turns or resizes the prim `local_id` with `transform`.
        async fn transform(
            &mut self,
            local_id: sl_proto::RegionLocalObjectId,
            transform: sl_client_tokio::ObjectTransform,
        ) -> Result<Vec<String>, TestError> {
            let local_id = sl_client_tokio::ScopedObjectId::new(self.circuit, local_id);
            self.edit(
                Command::UpdateObject {
                    local_id,
                    transform,
                },
                |event| matches!(event, ServerEvent::ObjectTransformSet { .. }),
            )
            .await
        }

        /// Ends the run.
        fn stop(self) {
            self.run.abort();
            self.forward.abort();
            self.grid.shutdown();
        }
    }

    /// The scripted box and its script item.
    fn script() -> Result<(sl_types::key::ObjectKey, sl_types::key::InventoryKey), TestError> {
        let entry = entry("scripted-box").ok_or("the catalogue has no scripted box")?;
        Ok((entry.full_id, echo_script_item().item_id))
    }

    /// The whole life of the catalogue's scripted box on a grid imitating
    /// `imitated`.
    async fn a_scripted_box_lives(imitated: ImitatedGrid) -> Result<(), TestError> {
        let mut scene = scene(imitated).await?;
        let (object_id, item_id) = script()?;

        // It runs from the start: its `state_entry` opened the listen.
        scene.tick(2).await?;
        assert!(
            scene.running().await?,
            "the fixture's script is not running"
        );
        scene.shout("hello").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await.as_deref(), Some("Echo: hello"));

        // The Running checkbox stops it, and a stopped script hears nothing.
        scene
            .send(
                Command::SetScriptRunning {
                    object_id,
                    item_id,
                    running: false,
                },
                |event| matches!(event, ServerEvent::SetScriptRunning { running: false, .. }),
            )
            .await?;
        assert!(!scene.running().await?, "the script still reads running");
        scene.shout("unheard").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await, None, "a stopped script answered");
        scene
            .send(
                Command::SetScriptRunning {
                    object_id,
                    item_id,
                    running: true,
                },
                |event| matches!(event, ServerEvent::SetScriptRunning { running: true, .. }),
            )
            .await?;
        scene.shout("again").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await.as_deref(), Some("Echo: again"));

        // A script that throws leaves the region ticking; how it stands
        // after is its engine's: Second Life stops it, YEngine leaves it
        // reading as running and answering nothing.
        scene.shout("throw").await?;
        scene.tick(2).await?;
        if imitated == ImitatedGrid::OpenSim {
            // YEngine's error line reaches every avatar in the region;
            // Second Life's carries a say's 20 m, short of the arrival point.
            let error = scene
                .next("the run-time error", |seen| match seen {
                    Seen::Chat(ChatType::DebugChannel, message) => Some(message),
                    _other => None,
                })
                .await?;
            assert!(!error.is_empty());
        }
        assert_eq!(
            scene.running().await?,
            imitated == ImitatedGrid::OpenSim,
            "the faulted script's run state"
        );
        scene.shout("held").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await, None, "a faulted script answered");

        // A reset releases it, and it runs from the top: its listen again.
        scene
            .send(Command::ResetScript { object_id, item_id }, |event| {
                matches!(event, ServerEvent::ResetScript { .. })
            })
            .await?;
        if imitated == ImitatedGrid::SecondLife {
            scene
                .send(
                    Command::SetScriptRunning {
                        object_id,
                        item_id,
                        running: true,
                    },
                    |event| matches!(event, ServerEvent::SetScriptRunning { running: true, .. }),
                )
                .await?;
        }
        scene.tick(2).await?;
        scene.shout("reset").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await.as_deref(), Some("Echo: reset"));

        // `llDie` takes the object out of the region, and the viewer is told.
        scene.shout("die").await?;
        scene.tick(2).await?;
        let gone = entry("scripted-box")
            .ok_or("the catalogue has no scripted box")?
            .local_id;
        let removed = scene
            .next("the scripted box's removal", |seen| match seen {
                Seen::Removed(local_id) if local_id == gone => Some(local_id),
                _other => None,
            })
            .await?;
        assert_eq!(removed, gone);
        scene.tick(1).await?;
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_scripted_box_lives_on_second_life() -> Result<(), TestError> {
        a_scripted_box_lives(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim, whose engine is YEngine.
    #[tokio::test]
    async fn a_scripted_box_lives_on_opensim() -> Result<(), TestError> {
        a_scripted_box_lives(ImitatedGrid::OpenSim).await
    }

    /// The counting box's script: it counts the lines said to it on channel
    /// 7 and answers each with the count, and shouts the count when its object
    /// is rezzed and when its region starts again.
    const COUNTER_SOURCE: &str = "integer heard;

default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    on_rez(integer start)
    {
        llShout(0, \"rezzed after \" + (string)heard);
    }

    changed(integer change)
    {
        if (change & CHANGED_REGION_START)
        {
            llShout(0, \"restarted after \" + (string)heard);
        }
    }

    listen(integer channel, string name, key id, string message)
    {
        heard += 1;
        llRegionSayTo(id, 0, \"heard \" + (string)heard);
    }
}
";

    /// The counting box's region-local id.
    const COUNTER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x500);

    /// Who owns every box [`region_of`] builds.
    fn box_owner() -> sl_types::key::AgentKey {
        sl_types::key::AgentKey::from(uuid::Uuid::from_u128(0xB0C0))
    }

    /// One scripted box of a test region: its region-local id, its script's
    /// source and the experience the script was compiled under.
    struct ScriptedBox {
        /// Its region-local id; its keys are minted from it.
        local_id: sl_proto::RegionLocalObjectId,
        /// Its script's source, running.
        source: String,
        /// The script's experience.
        experience: Option<sl_types::key::ExperienceKey>,
    }

    /// A region holding `boxes` in a row beside the arrival point, each with
    /// its one script running.
    fn region_of(boxes: &[ScriptedBox]) -> Result<sl_fake_grid::RegionFixture, TestError> {
        let owner = box_owner();
        let mut fixture = sl_fake_grid::RegionFixture::new();
        for (index, scripted) in (0_u16..).zip(boxes) {
            let id = u128::from(scripted.local_id.0) << 8;
            let key = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(id | 0x5));
            let asset = sl_proto::AssetKey::from(uuid::Uuid::from_u128(id | 0x6));
            fixture.world.objects.push(sl_fake_grid::world::box_prim(
                scripted.local_id,
                key,
                owner,
                sl_types::lsl::Vector {
                    x: 132.0 + 2.0 * f32::from(index),
                    y: 128.0,
                    z: 25.5,
                },
                sl_types::lsl::Vector {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            ));
            let item = sl_proto::TaskInventoryItem {
                item_id: sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(id | 0x7)),
                parent_task: key,
                asset_id: Some(asset),
                name: "Script".to_owned(),
                ..sl_fake_grid::scenario::stock_script_item()
            };
            let mut contents = sl_fake_grid::world::TaskInventory::stated(1, vec![item.clone()]);
            let _running = contents.running.insert(item.item_id);
            if let Some(experience) = scripted.experience {
                let _previous = contents.experiences.insert(item.item_id, experience);
            }
            fixture
                .world
                .add_task_inventory(scripted.local_id, contents)
                .map_err(|_contents| "the box is not in the region")?;
            let _previous = fixture
                .assets
                .insert(asset, scripted.source.as_bytes().to_vec());
        }
        Ok(fixture)
    }

    /// A region holding one box beside the arrival point, its script
    /// [`COUNTER_SOURCE`] running.
    fn counting_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        region_of(&[ScriptedBox {
            local_id: COUNTER,
            source: COUNTER_SOURCE.to_owned(),
            experience: None,
        }])
    }

    /// A script keeps its globals and its listen through a region restart,
    /// and through a take into inventory and a rez back out, told of each by
    /// `changed(CHANGED_REGION_START)` and by `on_rez`.
    async fn a_script_keeps_its_state(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = counting_region()?;
        // The box's owner, since nobody else may take it.
        let mut scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        assert_eq!(scene.count("one").await?, "heard 1");
        assert_eq!(scene.count("two").await?, "heard 2");

        scene.grid.restart_region(REGION, Duration::from_secs(30))?;
        scene.tick(2).await?;
        assert_eq!(scene.line("restarted after ").await?, "restarted after 2");
        assert_eq!(scene.count("three").await?, "heard 3");

        let objects = scene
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
            .ok_or("the account has no Objects folder")?;
        scene
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, COUNTER)],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(objects),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x7A)),
                group_id: None,
            })
            .await?;
        let item = scene
            .next("the taken item", |seen| match seen {
                Seen::Filed(item) => Some(item),
                _other => None,
            })
            .await?;
        // Gone from the region, the script with it: nothing answers.
        scene.tick(2).await?;
        scene.shout("away").await?;
        scene.tick(2).await?;
        assert_eq!(scene.echo().await, None);

        let landing = sl_types::lsl::Vector {
            x: 134.0,
            y: 128.0,
            z: 25.5,
        };
        scene
            .commands
            .send(Command::RezObjectFromInventory {
                params: Box::new(sl_client_tokio::RezObjectParams {
                    group_id: None,
                    from_task_id: None,
                    bypass_raycast: true,
                    ray_start: landing.clone(),
                    ray_end: landing,
                    ray_target_id: None,
                    ray_end_is_intersection: false,
                    rez_selected: false,
                    remove_item: false,
                    item_flags: item.flags,
                    group_mask: item.permissions.group,
                    everyone_mask: item.permissions.everyone,
                    next_owner_mask: item.permissions.next_owner,
                    item: sl_client_tokio::RestoreItem {
                        item_id: item.item_id,
                        folder_id: item.folder_id,
                        creator_id: item.creator_id,
                        owner: item.owner,
                        group: item.group,
                        permissions: item.permissions,
                        transaction_id: uuid::Uuid::from_u128(0x7B),
                        asset_type: item.item_type,
                        inv_type: item.inv_type,
                        flags: item.flags,
                        sale_type: sl_client_tokio::SaleType::from_code(item.sale_type),
                        sale_price: item.sale_price.clone(),
                        name: item.name.clone(),
                        description: item.description.clone(),
                        creation_date: item.creation_date,
                        crc: 0,
                    },
                }),
            })
            .await?;
        let _rezzed = scene
            .next("the rezzed box", |seen| match seen {
                Seen::Added(local_id) => Some(local_id),
                _other => None,
            })
            .await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("rezzed after ").await?, "rezzed after 3");
        assert_eq!(scene.count("four").await?, "heard 4");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_keeps_its_state_on_second_life() -> Result<(), TestError> {
        a_script_keeps_its_state(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_keeps_its_state_on_opensim() -> Result<(), TestError> {
        a_script_keeps_its_state(ImitatedGrid::OpenSim).await
    }

    /// A script of an experience that asks the avatar who says `name` on
    /// channel 7 for the experience's permissions, and tells it the answer.
    fn asking_source(name: &str) -> String {
        format!(
            "default
{{
    state_entry()
    {{
        llListen(7, \"\", NULL_KEY, \"{name}\");
    }}

    listen(integer channel, string speaker, key id, string message)
    {{
        llRequestExperiencePermissions(id, \"\");
    }}

    experience_permissions(key agent)
    {{
        llRegionSayTo(agent, 0, \"{name} granted\");
    }}

    experience_permissions_denied(key agent, integer reason)
    {{
        llRegionSayTo(agent, 0, \"{name} denied \" + (string)reason);
    }}
}}
"
        )
    }

    /// A box at `local_id` whose script, of `experience`, answers to `name`.
    fn asking_box(
        local_id: u32,
        name: &str,
        experience: sl_types::key::ExperienceKey,
    ) -> ScriptedBox {
        ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(local_id),
            source: asking_source(name),
            experience: Some(experience),
        }
    }

    /// The experience no fixture list mentions: the agent has answered
    /// nothing of it, and it is grid-wide, so it may run anywhere.
    fn stranger() -> sl_types::key::ExperienceKey {
        sl_fake_grid::experiences::stranger_experience()
    }

    /// An experience script asks; accepting it allows the experience for the
    /// agent, so a second script of it is granted without a question; and a
    /// suspended experience, or one the estate blocks, is refused before
    /// anybody is asked.
    #[tokio::test]
    async fn an_experience_once_allowed_is_allowed_for_its_every_script() -> Result<(), TestError> {
        let workshop = sl_fake_grid::experiences::catalogue()
            .into_iter()
            .find(|record| record.name == "Fake Grid Workshop")
            .ok_or("the catalogue has no workshop")?
            .public_id;
        let blocked = sl_fake_grid::experiences::ExperienceLand::default()
            .blocked
            .first()
            .copied()
            .ok_or("the estate blocks no experience")?;
        let region = region_of(&[
            asking_box(0x600, "A", stranger()),
            asking_box(0x601, "B", stranger()),
            asking_box(0x602, "C", workshop),
            asking_box(0x603, "D", blocked),
        ])?;
        let mut scene = scene_of(ImitatedGrid::SecondLife, region).await?;
        scene.tick(2).await?;

        let question = scene.ask("A").await?;
        assert_eq!(question.experience_id, Some(stranger()));
        scene.answer(&question, question.permissions).await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("A ").await?, "A granted");
        let allowed = scene
            .agent
            .with_sim(|sim| sim.experiences().agent_permissions().0)
            .await;
        assert!(
            allowed.contains(&stranger()),
            "accepting did not allow the experience: {allowed:?}"
        );

        scene.shout("B").await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("B ").await?, "B granted");

        scene.shout("C").await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("C ").await?, "C denied 9");

        scene.shout("D").await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("D ").await?, "D denied 17");
        scene.stop();
        Ok(())
    }

    /// A refusal is the script's `XP_ERROR_NOT_PERMITTED` and records
    /// nothing, so the next request asks again; a question nobody answers
    /// times out after five minutes as `XP_ERROR_REQUEST_PERM_TIMEOUT`.
    #[tokio::test]
    async fn an_experience_question_refused_or_unanswered() -> Result<(), TestError> {
        let region = region_of(&[asking_box(0x600, "A", stranger())])?;
        let step = Duration::from_secs(10);
        let mut scene = scene_stepped(ImitatedGrid::SecondLife, region, step).await?;
        scene.tick(2).await?;

        let question = scene.ask("A").await?;
        scene
            .answer(&question, sl_types::lsl::ScriptPermissions(0))
            .await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("A ").await?, "A denied 4");

        let _again = scene.ask("A").await?;
        // Five minutes of ten-second ticks, and the one the answer runs in.
        scene.tick(30).await?;
        assert_eq!(scene.line("A ").await?, "A denied 18");
        let (allowed, blocked) = scene
            .agent
            .with_sim(|sim| sim.experiences().agent_permissions())
            .await;
        assert!(!allowed.contains(&stranger()) && !blocked.contains(&stranger()));
        scene.stop();
        Ok(())
    }

    /// A script that, asked on channel 7, gives `llSetPrimitiveParams` a rule
    /// no grid has.
    const UNKNOWN_RULE_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"rule\");
    }

    listen(integer channel, string speaker, key id, string message)
    {
        llSetPrimitiveParams([999]);
    }
}
";

    /// Second Life tells a rule list's complaint to the owner alone
    /// (`errors/owner-lines`): the owner's viewer is sent it as a script
    /// error, wherever in the region it stands — here past a say's 20 m.
    #[tokio::test]
    async fn a_rule_lists_complaint_reaches_the_owners_viewer() -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0x700),
            source: UNKNOWN_RULE_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_with(
            ImitatedGrid::SecondLife,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        scene.shout("rule").await?;
        scene.tick(2).await?;
        let said = scene
            .next("the complaint", |seen| match seen {
                Seen::Chat(ChatType::DebugChannel, message) => Some(message),
                _other => None,
            })
            .await?;
        scene.stop();
        assert_eq!(
            said,
            "llSetPrimitiveParams error running rule #1: unknown rule."
        );
        Ok(())
    }

    /// A script asking the simulator's version on channel 7 (a function
    /// OpenSim gates at threat level `High`), and saying it.
    const VERSION_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"name\");
    }

    listen(integer channel, string speaker, key id, string message)
    {
        llShout(0, \"version: \" + osGetSimulatorVersion());
    }
}
";

    /// Whether the script of a box owned by an account of `god_level`, in a
    /// region whose `[OSSL]` allows `osGetSimulatorVersion` to gods alone, is
    /// let call it: the version, or YEngine's refusal on the debug channel.
    async fn version_for(god_level: u8) -> Result<String, TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0x700),
            source: VERSION_SOURCE.to_owned(),
            experience: None,
        }])?;
        let ossl = sl_lsl_runtime::vm::ossl::Settings::from_ini(
            "[OSSL]\nAllow_osGetSimulatorVersion = GOD\n",
        );
        assert_eq!(ossl.ignored, Vec::<String>::new());
        let mut scene = scene_with(
            ImitatedGrid::OpenSim,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(ossl),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                god_level,
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        scene.shout("name").await?;
        scene.tick(2).await?;
        let said = scene
            .next("the version or the refusal", |seen| match seen {
                Seen::Chat(ChatType::DebugChannel, message) => Some(message),
                Seen::Chat(_, message) if message.starts_with("version: ") => Some(message),
                _other => None,
            })
            .await?;
        scene.stop();
        Ok(said)
    }

    /// The region's `[OSSL]` settings are the engine's, and a god — an
    /// account of god level 200 or more — is what `GOD` admits.
    #[tokio::test]
    async fn the_region_ossl_settings_admit_a_god_alone() -> Result<(), TestError> {
        let god = version_for(200).await?;
        assert!(god.starts_with("version: "), "a god was refused: {god}");
        let resident = version_for(0).await?;
        assert!(
            resident.contains("osGetSimulatorVersion permission denied"),
            "a resident was let through: {resident}"
        );
        Ok(())
    }

    // ---- Sitting and wearing ---------------------------------------------

    /// A seat whose script sets a sit target, says on a link change how many
    /// links the object has, who is on its target and whose the last link
    /// is, and on channel 7 clears its target ("clear") or stands the
    /// speaker up ("unsit").
    const SEAT_SOURCE: &str = "default
{
    state_entry()
    {
        llSitTarget(<0.0, 0.0, 0.5>, llEuler2Rot(<0.0, 0.0, PI_BY_TWO>));
        llListen(7, \"\", NULL_KEY, \"\");
    }

    changed(integer change)
    {
        if (change & CHANGED_LINK)
        {
            integer links = llGetNumberOfPrims();
            llShout(0, \"link \" + (string)links + \" \" + (string)llAvatarOnSitTarget()
                + \" \" + (string)llGetLinkKey(links));
        }
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"clear\")
        {
            llSitTarget(ZERO_VECTOR, ZERO_ROTATION);
        }
        else if (message == \"unsit\")
        {
            llUnSit(id);
        }
    }
}
";

    /// The seat's region-local id.
    const SEAT: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x700);

    /// A grid imitating `imitated` with [`SEAT`] beside the arrival point,
    /// running `source`, the client's account owning it.
    async fn seat_scene(imitated: ImitatedGrid, source: &str) -> Result<Scene, TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: SEAT,
            source: source.to_owned(),
            experience: None,
        }])?;
        let scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        Ok(scene)
    }

    /// The seat's full id, as [`region_of`] mints it.
    fn seat_key() -> sl_types::key::ObjectKey {
        sl_types::key::ObjectKey::from(uuid::Uuid::from_u128((u128::from(SEAT.0) << 8) | 0x5))
    }

    /// A vector of three components.
    const fn at(x: f32, y: f32, z: f32) -> sl_types::lsl::Vector {
        sl_types::lsl::Vector { x, y, z }
    }

    /// Whether two vectors are the same within a centimetre.
    fn near(a: &sl_types::lsl::Vector, b: &sl_types::lsl::Vector) -> bool {
        (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01 && (a.z - b.z).abs() < 0.01
    }

    /// The key a script prints for nobody.
    const NULL_KEY: &str = "00000000-0000-0000-0000-000000000000";

    /// The whole of a scripted seat on `imitated`: a sit on its target (the
    /// response stating the seated position on Second Life and the target on
    /// OpenSim, the avatar 0.35 m above the target either way), the script
    /// counting the sitter as its last link; a stand; a sit with the target
    /// cleared, placed as the grid places a sit on a prim without one and
    /// nobody on the target; and `llUnSit` standing the avatar.
    async fn a_scripted_seat_seats_and_counts_its_sitter(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut scene = seat_scene(imitated, SEAT_SOURCE).await?;
        let me = scene.agent.agent_id().uuid().to_string();

        let (stated, parent, offset) = scene.sit().await?;
        let target = if imitated == ImitatedGrid::SecondLife {
            0.85
        } else {
            0.5
        };
        assert!(
            near(&stated, &at(0.0, 0.0, target)),
            "{imitated:?} stated {stated:?}"
        );
        assert_eq!(parent, SEAT);
        assert!(
            near(&offset, &at(0.0, 0.0, 0.85)),
            "{imitated:?} seated at {offset:?}"
        );
        assert_eq!(
            scene.agent.with_sim(|sim| sim.seated_on()).await,
            Some(seat_key()),
            "the request alone seats the avatar"
        );
        scene.tick(2).await?;
        assert_eq!(scene.line("link ").await?, format!("link 2 {me} {me}"));

        scene.commands.send(Command::Stand).await?;
        let (parent, _standing) = scene.own_avatar().await?;
        assert_eq!(parent, sl_proto::RegionLocalObjectId(0));
        scene.tick(2).await?;
        let lone = if imitated == ImitatedGrid::SecondLife {
            NULL_KEY.to_owned()
        } else {
            seat_key().uuid().to_string()
        };
        assert_eq!(
            scene.line("link ").await?,
            format!("link 1 {NULL_KEY} {lone}")
        );

        scene.say_seven("clear").await?;
        scene.tick(2).await?;
        let (stated, parent, offset) = scene.sit().await?;
        let policy = imitated.sit_policy().plain_seat;
        let placed = at(policy.off_centre_m, 0.0, policy.above_m);
        assert_eq!(parent, SEAT);
        assert!(near(&offset, &placed), "{imitated:?} put it at {offset:?}");
        assert!(
            near(
                &stated,
                &at(placed.x, 0.0, placed.z - policy.stated_below_m)
            ),
            "{imitated:?} stated {stated:?}"
        );
        scene.tick(2).await?;
        assert_eq!(
            scene.line("link ").await?,
            format!("link 2 {NULL_KEY} {me}")
        );

        scene.say_seven("unsit").await?;
        scene.tick(2).await?;
        let (parent, _standing) = scene.own_avatar().await?;
        assert_eq!(
            parent,
            sl_proto::RegionLocalObjectId(0),
            "llUnSit left it seated"
        );
        assert_eq!(scene.agent.with_sim(|sim| sim.seated_on()).await, None);
        scene.tick(2).await?;
        assert_eq!(
            scene.line("link ").await?,
            format!("link 1 {NULL_KEY} {lone}")
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_scripted_seat_seats_and_counts_its_sitter_on_second_life() -> Result<(), TestError> {
        a_scripted_seat_seats_and_counts_its_sitter(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_scripted_seat_seats_and_counts_its_sitter_on_opensim() -> Result<(), TestError> {
        a_scripted_seat_seats_and_counts_its_sitter(ImitatedGrid::OpenSim).await
    }

    /// A target somebody took seats the next avatar as a prim without one
    /// does — 0.54 m higher on Second Life, where it would have sat alone on
    /// OpenSim — and `llAvatarOnSitTarget` goes on naming the first.
    #[tokio::test]
    async fn a_taken_target_seats_the_next_avatar_beside_it() -> Result<(), TestError> {
        for imitated in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut scene = seat_scene(imitated, SEAT_SOURCE).await?;
            let first = sl_types::key::AgentKey::from(uuid::Uuid::from_u128(0xF125));
            scene
                .agent
                .with_world(|world, _sim| {
                    world.objects.sit(
                        first,
                        SEAT,
                        (
                            at(0.0, 0.0, 0.85),
                            sl_types::lsl::Rotation {
                                x: 0.0,
                                y: 0.0,
                                z: 0.0,
                                s: 1.0,
                            },
                        ),
                        true,
                    )
                })
                .await
                .ok_or("the seat is not in the region")?;
            let (_stated, _parent, offset) = scene.sit().await?;
            let policy = imitated.sit_policy();
            let placed = at(
                policy.plain_seat.off_centre_m,
                0.0,
                policy.plain_seat.above_m + policy.shared_seat_raise_m,
            );
            assert!(near(&offset, &placed), "{imitated:?} put it at {offset:?}");
            scene.tick(2).await?;
            let me = scene.agent.agent_id().uuid();
            assert_eq!(
                scene.line("link ").await?,
                format!("link 3 {} {me}", first.uuid()),
                "{imitated:?}"
            );
            scene.stop();
        }
        Ok(())
    }

    /// A seat without a target is answered from within reach alone on Second
    /// Life — no response, no alert, from 22 m — and from anywhere on
    /// OpenSim.
    #[tokio::test]
    async fn a_far_seat_without_a_target_is_answered_on_opensim_alone() -> Result<(), TestError> {
        for imitated in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let mut scene = seat_scene(imitated, "default { state_entry() { } }").await?;
            scene
                .agent
                .with_world(|world, _sim| {
                    if let Some(mut seat) = world.objects.get_mut(SEAT) {
                        seat.motion.position.x = 150.0;
                    }
                })
                .await;
            scene
                .commands
                .send(Command::Sit {
                    target: seat_key(),
                    offset: at(0.0, 0.0, 0.0),
                })
                .await?;
            let answered = tokio::time::timeout(QUIET, async {
                while let Some(seen) = scene.seen.recv().await {
                    if matches!(seen, Seen::Sat(..)) {
                        return true;
                    }
                }
                false
            })
            .await
            .unwrap_or(false);
            assert_eq!(answered, imitated == ImitatedGrid::OpenSim, "{imitated:?}");
            scene.stop();
        }
        Ok(())
    }

    /// An object that says what it is told of being worn: every `changed`,
    /// every `attach` with whether it names somebody and the point it is on,
    /// and on "wear" asks its owner to let it attach itself to the left
    /// hand.
    const WORN_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    changed(integer change)
    {
        llShout(0, \"changed \" + (string)change);
    }

    attach(key id)
    {
        llShout(0, \"attach \" + (string)(id != NULL_KEY) + \" \" + (string)llGetAttached());
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"wear\")
        {
            llRequestPermissions(llGetOwner(), PERMISSION_ATTACH);
        }
        else if (message == \"where\")
        {
            llShout(0, \"where \" + (string)(llGetPos() == llGetRootPosition())
                + \" \" + (string)llGetLocalPos() + \" \" + (string)llGetPos());
        }
    }

    run_time_permissions(integer granted)
    {
        if (granted & PERMISSION_ATTACH)
        {
            llAttachToAvatar(ATTACH_LHAND);
        }
    }
}
";

    /// The lines a wear and a drop raise on `imitated`: OpenSim's own
    /// position change twice before a wear and once before a drop, then
    /// `attach` (`events/attach`).
    fn worn_lines(imitated: ImitatedGrid, worn: bool) -> Vec<String> {
        let moves = match (imitated, worn) {
            (ImitatedGrid::SecondLife, _) => 0,
            (ImitatedGrid::OpenSim, true) => 2,
            (ImitatedGrid::OpenSim, false) => 1,
        };
        let mut lines = vec!["changed 32768".to_owned(); moves];
        lines.push(if worn { "attach 1 5" } else { "attach 0 0" }.to_owned());
        lines
    }

    /// Worn from the ground, dropped, and worn again by its own script: the
    /// same object each time, the client shown it on its avatar's left hand,
    /// the script told as each grid tells it.
    async fn an_object_is_worn_dropped_and_worn_again(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut scene = seat_scene(imitated, WORN_SOURCE).await?;
        scene
            .commands
            .send(Command::AttachObject {
                local_id: sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT),
                attachment_point: sl_proto::AttachmentPoint::LeftHand,
                mode: sl_proto::AttachmentMode::Add,
                rotation: sl_types::lsl::Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
            })
            .await?;
        // The seat was sent once already, flagged scripted as its script
        // started: the update that matters is the one that wears it.
        let worn = scene
            .next("the worn object", |seen| match seen {
                Seen::Updated(object)
                    if object.local_id == SEAT && object.attachment_point_id().is_some() =>
                {
                    Some(object)
                }
                _other => None,
            })
            .await?;
        assert_eq!(worn.attachment_point_id(), Some(5));
        assert_ne!(worn.parent_id, sl_proto::RegionLocalObjectId(0), "{worn:?}");
        scene.tick(6).await?;
        assert_eq!(
            scene.lines(worn_lines(imitated, true).len()).await?,
            worn_lines(imitated, true)
        );
        scene.say_seven("where").await?;
        scene.tick(2).await?;
        let standing = scene
            .agent
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        // Worn, it stands where its wearer does, on its point's own origin.
        assert_eq!(
            scene.line("where ").await?,
            format!(
                "where 1 {} {}",
                said_vector(imitated, 0.0, 0.0, 0.0),
                said_vector(imitated, standing.x(), standing.y(), standing.z())
            )
        );

        scene
            .commands
            .send(Command::DropAttachments {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT)],
            })
            .await?;
        let dropped = scene
            .next("the dropped object", |seen| match seen {
                Seen::Updated(object) if object.local_id == SEAT => Some(object),
                _other => None,
            })
            .await?;
        assert_eq!(dropped.parent_id, sl_proto::RegionLocalObjectId(0));
        assert_eq!(dropped.attachment_point_id(), None);
        scene.tick(6).await?;
        assert_eq!(
            scene.lines(worn_lines(imitated, false).len()).await?,
            worn_lines(imitated, false)
        );

        let question = scene.ask("wear").await?;
        scene.answer(&question, question.permissions).await?;
        scene.tick(2).await?;
        let worn = scene
            .next("the object worn by its script", |seen| match seen {
                Seen::Updated(object) if object.local_id == SEAT => Some(object),
                _other => None,
            })
            .await?;
        assert_eq!(worn.attachment_point_id(), Some(5));
        scene.tick(6).await?;
        assert_eq!(
            scene.lines(worn_lines(imitated, true).len()).await?,
            worn_lines(imitated, true)
        );
        scene.stop();
        Ok(())
    }

    /// Worn from the ground and taken off into the inventory: killed for the
    /// client at once, and its script hears `attach(NULL_KEY)` — on OpenSim
    /// after its own `changed(32768)` — in the tick it has before it leaves
    /// the region.
    async fn an_object_taken_off_hears_it_before_it_leaves(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut scene = seat_scene(imitated, WORN_SOURCE).await?;
        scene
            .commands
            .send(Command::AttachObject {
                local_id: sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT),
                attachment_point: sl_proto::AttachmentPoint::LeftHand,
                mode: sl_proto::AttachmentMode::Add,
                rotation: sl_types::lsl::Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
            })
            .await?;
        let _worn = scene
            .next("the worn object", |seen| match seen {
                Seen::Updated(object)
                    if object.local_id == SEAT && object.attachment_point_id().is_some() =>
                {
                    Some(object)
                }
                _other => None,
            })
            .await?;
        scene.tick(6).await?;
        assert_eq!(
            scene.lines(worn_lines(imitated, true).len()).await?,
            worn_lines(imitated, true)
        );
        scene
            .commands
            .send(Command::DetachObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT)],
            })
            .await?;
        scene
            .next("the kill", |seen| match seen {
                Seen::Removed(local_id) if local_id == SEAT => Some(()),
                _other => None,
            })
            .await?;
        scene.tick(4).await?;
        assert_eq!(
            scene.lines(worn_lines(imitated, false).len()).await?,
            worn_lines(imitated, false)
        );
        scene.stop();
        Ok(())
    }

    /// What a scripted object worn is reported using (`AttachmentResources`):
    /// listed under its point by its LSL constant, with a Mono script's
    /// memory on Second Life and none on OpenSim, the summary summing it; and
    /// nothing once it is taken off (`avatar-render-info`, 2026-10-21).
    async fn a_worn_scripted_object_is_reported_using_its_scripts(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut scene = seat_scene(imitated, WORN_SOURCE).await?;
        scene
            .commands
            .send(Command::AttachObject {
                local_id: sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT),
                attachment_point: sl_proto::AttachmentPoint::LeftHand,
                mode: sl_proto::AttachmentMode::Add,
                rotation: sl_types::lsl::Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
            })
            .await?;
        scene.tick(2).await?;
        scene
            .commands
            .send(Command::RequestAttachmentResources)
            .await?;
        let report = scene
            .next("the attachment resources", |seen| match seen {
                Seen::Resources(report) => Some(report),
                _other => None,
            })
            .await?;
        let location = report.attachments.first().ok_or("nothing reported")?;
        assert_eq!(location.location, "ATTACH_LHAND", "{imitated:?}");
        let object = location.objects.first().ok_or("no object at the point")?;
        assert_eq!(object.id, seat_key().uuid(), "{imitated:?}");
        let memory = match imitated {
            ImitatedGrid::SecondLife => Some(0x0001_0000),
            ImitatedGrid::OpenSim => None,
        };
        assert_eq!(object.resources.memory, memory, "{imitated:?}");
        let used = report
            .summary
            .used
            .iter()
            .find(|amount| amount.resource_type == "memory")
            .map(|amount| amount.amount);
        assert_eq!(used, Some(memory.unwrap_or(0)), "{imitated:?}");

        scene
            .commands
            .send(Command::DetachObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT)],
            })
            .await?;
        scene.tick(2).await?;
        scene
            .commands
            .send(Command::RequestAttachmentResources)
            .await?;
        let report = scene
            .next("the attachment resources after", |seen| match seen {
                Seen::Resources(report) => Some(report),
                _other => None,
            })
            .await?;
        assert!(report.attachments.is_empty(), "{imitated:?}: {report:?}");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_worn_scripted_object_is_reported_using_its_scripts_on_second_life()
    -> Result<(), TestError> {
        a_worn_scripted_object_is_reported_using_its_scripts(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_worn_scripted_object_is_reported_using_its_scripts_on_opensim()
    -> Result<(), TestError> {
        a_worn_scripted_object_is_reported_using_its_scripts(ImitatedGrid::OpenSim).await
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn an_object_taken_off_hears_it_before_it_leaves_on_second_life() -> Result<(), TestError>
    {
        an_object_taken_off_hears_it_before_it_leaves(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn an_object_taken_off_hears_it_before_it_leaves_on_opensim() -> Result<(), TestError> {
        an_object_taken_off_hears_it_before_it_leaves(ImitatedGrid::OpenSim).await
    }

    /// A worn object that shouts each `changed` it hears with the region it
    /// hears it in.
    const TRAVELLER_SOURCE: &str = "default
{
    changed(integer change)
    {
        llShout(0, \"changed \" + (string)change + \" \" + llGetRegionName());
    }
}
";

    /// The region east of the scene's, ticking by itself.
    fn east_region() -> RegionConfig {
        RegionConfig {
            name: "Fake Region East".to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_add(1),
            ..RegionConfig::default()
        }
    }

    /// Teleports the agent to `at` in the region called `region`.
    async fn teleport(scene: &Scene, region: &str, at: (f32, f32, f32)) -> Result<(), TestError> {
        let region_handle = scene.grid.region_handle(region).ok_or("no such region")?;
        scene
            .commands
            .send(Command::Teleport {
                region_handle,
                position: sl_types::map::RegionCoordinates::new(at.0, at.1, at.2),
                look_at: sl_types::lsl::Vector {
                    x: 1.0,
                    y: 0.0,
                    z: 0.0,
                },
            })
            .await?;
        Ok(())
    }

    /// The next `count` lines starting with `changed `, the scene's
    /// region ticked meanwhile: a teleport out of it waits on its tick.
    async fn changes_ticking(scene: &mut Scene, count: usize) -> Result<Vec<String>, TestError> {
        let grid = &scene.grid;
        let seen = &mut scene.seen;
        let ticking = async {
            while grid.advance_one_tick(REGION).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let wanted = async {
            let mut lines = Vec::with_capacity(count);
            while lines.len() < count {
                match seen.recv().await {
                    Some(Seen::Chat(_, message)) if message.starts_with("changed ") => {
                        lines.push(message);
                    }
                    Some(_other) => {}
                    None => break,
                }
            }
            lines
        };
        let lines = tokio::time::timeout(WAIT, async {
            tokio::select! {
                () = ticking => Vec::new(),
                lines = wanted => lines,
            }
        })
        .await
        .map_err(|_elapsed| format!("fewer than {count} changes came"))?;
        Ok(lines)
    }

    /// Worn to the region next door and back: on OpenSim its script hears its
    /// own `changed(32768)` in the region it is leaving, before
    /// `CHANGED_REGION | CHANGED_TELEPORT` in the one it arrives in; on Second
    /// Life the arrival alone (`events/changed-worn`).
    async fn a_worn_script_hears_its_departure_where_it_leaves(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: SEAT,
            source: TRAVELLER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_beside(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
            vec![east_region()],
        )
        .await?;
        scene.tick(2).await?;
        scene
            .commands
            .send(Command::AttachObject {
                local_id: sl_client_tokio::ScopedObjectId::new(scene.circuit, SEAT),
                attachment_point: sl_proto::AttachmentPoint::LeftHand,
                mode: sl_proto::AttachmentMode::Add,
                rotation: sl_types::lsl::Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
            })
            .await?;
        let _worn = scene
            .next("the worn object", |seen| match seen {
                Seen::Updated(object)
                    if object.local_id == SEAT && object.attachment_point_id().is_some() =>
                {
                    Some(object)
                }
                _other => None,
            })
            .await?;
        scene.tick(6).await?;
        let wear = worn_lines(imitated, true).len().saturating_sub(1);
        let _wear = changes_ticking(&mut scene, wear).await?;

        let opensim = imitated == ImitatedGrid::OpenSim;
        let trip = |from: &str, to: &str| {
            let mut lines = Vec::new();
            if opensim {
                lines.push(format!("changed 32768 {from}"));
            }
            lines.push(format!("changed 768 {to}"));
            lines
        };
        teleport(&scene, "Fake Region East", (70.0, 128.0, 26.0)).await?;
        let away = trip(REGION, "Fake Region East");
        assert_eq!(
            changes_ticking(&mut scene, away.len()).await?,
            away,
            "{imitated:?}"
        );
        teleport(&scene, REGION, (128.0, 128.0, 26.0)).await?;
        let back = trip("Fake Region East", REGION);
        assert_eq!(
            changes_ticking(&mut scene, back.len()).await?,
            back,
            "{imitated:?}"
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_worn_script_hears_its_departure_where_it_leaves_on_second_life()
    -> Result<(), TestError> {
        a_worn_script_hears_its_departure_where_it_leaves(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_worn_script_hears_its_departure_where_it_leaves_on_opensim() -> Result<(), TestError>
    {
        a_worn_script_hears_its_departure_where_it_leaves(ImitatedGrid::OpenSim).await
    }

    /// A script that, told `go` on channel 7, walks its object east into the
    /// next region and back, counting the changes it hears in a global (but
    /// OpenSim's `CHANGED_POSITION`) and telling its owner the one it hears
    /// home again.
    const CROSSER_SOURCE: &str = "integer crossings;
default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"go\");
    }
    listen(integer channel, string name, key id, string message)
    {
        llSetRegionPos(<252.0, 128.0, 25.5>);
        llSetPos(<258.0, 128.0, 25.5>);
        llSetTimerEvent(0.5);
    }
    timer()
    {
        if (llGetRegionName() == \"Fake Region East\")
        {
            llSetPos(llGetPos() - <8.0, 0.0, 0.0>);
        }
    }
    changed(integer change)
    {
        // OpenSim's moves raise a bit of their own.
        change = change & ~32768;
        if (change == 0)
        {
            return;
        }
        ++crossings;
        if (llGetRegionName() != \"Fake Region East\")
        {
            llSetTimerEvent(0.0);
            llRegionSayTo(llGetOwner(), 0, \"changed \" + (string)change + \" \"
                + llGetRegionName() + \" \" + (string)crossings);
        }
    }
}
";

    /// An object a script moves over the region's east edge crosses into the
    /// neighbour there, leaving the region, and its script runs on there:
    /// moved back, it hears `CHANGED_REGION` at home with its global counting
    /// both crossings; on OpenSim with `CHANGED_TELEPORT`, as the owner's
    /// presence there came by its login (`events/changed-crossing`).
    async fn an_object_crosses_into_the_next_region(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: SEAT,
            source: CROSSER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_beside(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
            vec![east_region()],
        )
        .await?;
        scene.tick(2).await?;
        scene.shout("go").await?;
        let home = if imitated == ImitatedGrid::OpenSim {
            format!("changed 768 {REGION} 2")
        } else {
            format!("changed 256 {REGION} 2")
        };
        assert_eq!(
            changes_ticking(&mut scene, 1).await?,
            vec![home],
            "{imitated:?}"
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn an_object_crosses_into_the_next_region_on_second_life() -> Result<(), TestError> {
        an_object_crosses_into_the_next_region(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn an_object_crosses_into_the_next_region_on_opensim() -> Result<(), TestError> {
        an_object_crosses_into_the_next_region(ImitatedGrid::OpenSim).await
    }

    /// A script that `osTeleportObject`s its object over the region's west
    /// edge, where there is no neighbour, says what that answered and where
    /// it left it, then asks [`SENDER_SOURCE`] to teleport it over the east
    /// edge into the neighbour there, keeping what the sender says it was
    /// answered, and steps home from the neighbour as [`CROSSER_SOURCE`]
    /// does. Every line starts `changed `, which [`changes_ticking`]
    /// collects.
    const TELEPORTER_SOURCE: &str = "integer crossings;
integer heard = -9;
default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"go\");
        llListen(8, \"\", NULL_KEY, \"\");
    }
    listen(integer channel, string name, key id, string message)
    {
        if (channel == 8)
        {
            heard = (integer)message;
            return;
        }
        llSetRegionPos(<252.0, 128.0, 25.5>);
        integer west = osTeleportObject(llGetKey(), <-2.0, 128.0, 25.5>, ZERO_ROTATION, 0);
        vector here = llGetPos();
        llRegionSay(9, \"send\");
        llRegionSayTo(llGetOwner(), 0, \"changed answered \" + (string)west + \" \"
            + (string)llRound(here.x));
        llSetTimerEvent(0.5);
    }
    timer()
    {
        if (llGetRegionName() == \"Fake Region East\")
        {
            llSetPos(llGetPos() - <8.0, 0.0, 0.0>);
        }
    }
    changed(integer change)
    {
        change = change & ~32768;
        if (change == 0)
        {
            return;
        }
        ++crossings;
        if (llGetRegionName() != \"Fake Region East\")
        {
            llSetTimerEvent(0.0);
            llRegionSayTo(llGetOwner(), 0, \"changed \" + (string)change + \" \"
                + llGetRegionName() + \" \" + (string)crossings + \" heard \" + (string)heard);
        }
    }
}
";

    /// A script that, asked on channel 9, `osTeleportObject`s the asker over
    /// the region's east edge and says on channel 8, in the same event, what
    /// that answered.
    const SENDER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(9, \"\", NULL_KEY, \"send\");
    }
    listen(integer channel, string name, key id, string message)
    {
        integer got = osTeleportObject(id, <258.0, 128.0, 25.5>, ZERO_ROTATION, 0);
        llRegionSay(8, (string)got);
    }
}
";

    /// The box running [`SENDER_SOURCE`].
    const SENDER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x701);

    /// `osTeleportObject` to a point off the region answers 0, as OpenSim's
    /// asynchronous crossing does: over an edge with no neighbour the object
    /// stays where it was; into a neighbour it crosses once OpenSim's next
    /// async pass has handed its scripts what they heard, so it hears the
    /// line its sender said in the same event as the call; its script runs on
    /// there, and moved back it hears `CHANGED_REGION | CHANGED_TELEPORT` at
    /// home, as after any crossing (`events/os-teleport-crossing`). The
    /// region allows the function to everyone, as the local OpenSim was set
    /// to for the probe.
    #[tokio::test]
    async fn an_object_teleports_itself_into_the_next_region_on_opensim() -> Result<(), TestError> {
        let region = region_of(&[
            ScriptedBox {
                local_id: SEAT,
                source: TELEPORTER_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: SENDER,
                source: SENDER_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        let mut ossl = sl_lsl_runtime::vm::ossl::Settings::stock();
        let _stock = ossl.permits.insert(
            "osTeleportObject".to_owned(),
            sl_lsl_runtime::vm::ossl::Permit {
                everyone: true,
                ..sl_lsl_runtime::vm::ossl::Permit::default()
            },
        );
        let mut scene = scene_beside(
            ImitatedGrid::OpenSim,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(ossl),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
            vec![east_region()],
        )
        .await?;
        scene.tick(2).await?;
        scene.shout("go").await?;
        assert_eq!(
            changes_ticking(&mut scene, 2).await?,
            vec![
                "changed answered 0 252".to_owned(),
                format!("changed 768 {REGION} 2 heard 0")
            ]
        );
        scene.stop();
        Ok(())
    }

    /// A script that, told "go" on channel 7, `osTeleportObject`s its object
    /// into the region two to the west, says what that answered, and there
    /// teleports itself back the same way; home again, it says what it heard
    /// and what the call back answered. Every line starts `changed `, which
    /// [`changes_ticking`] collects.
    const FAR_TELEPORTER_SOURCE: &str = "integer crossings;
integer back = -9;
default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"go\");
    }
    listen(integer channel, string name, key id, string message)
    {
        integer got = osTeleportObject(llGetKey(), <-412.0, 128.0, 25.5>, ZERO_ROTATION, 0);
        llRegionSayTo(llGetOwner(), 0, \"changed answered \" + (string)got);
    }
    changed(integer change)
    {
        change = change & ~32768;
        if (change == 0)
        {
            return;
        }
        ++crossings;
        if (llGetRegionName() == \"Fake Region Two West\")
        {
            back = osTeleportObject(llGetKey(), llGetPos() + <512.0, 0.0, 0.0>, ZERO_ROTATION, 0);
            return;
        }
        llRegionSayTo(llGetOwner(), 0, \"changed \" + (string)change + \" \"
            + llGetRegionName() + \" \" + (string)crossings + \" back \" + (string)back);
    }
}
";

    /// `osTeleportObject` reaches a region that does not touch the object's,
    /// as OpenSim's does, which asks its grid for whatever region holds the
    /// point (`events/os-teleport-far`, 2026-12-10): it answers 0, the object
    /// goes two regions west and hears `CHANGED_REGION` there, teleports
    /// itself back the same way, answered 0 again, and hears
    /// `CHANGED_REGION | CHANGED_TELEPORT` at home, where its owner logged in.
    #[tokio::test]
    async fn an_object_teleports_itself_two_regions_away_on_opensim() -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: SEAT,
            source: FAR_TELEPORTER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut ossl = sl_lsl_runtime::vm::ossl::Settings::stock();
        let _stock = ossl.permits.insert(
            "osTeleportObject".to_owned(),
            sl_lsl_runtime::vm::ossl::Permit {
                everyone: true,
                ..sl_lsl_runtime::vm::ossl::Permit::default()
            },
        );
        let two_west = RegionConfig {
            name: "Fake Region Two West".to_owned(),
            grid_x: RegionConfig::default().grid_x.saturating_sub(2),
            ossl: Some(ossl.clone()),
            ..RegionConfig::default()
        };
        let mut scene = scene_beside(
            ImitatedGrid::OpenSim,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(ossl),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
            vec![two_west],
        )
        .await?;
        scene.tick(2).await?;
        scene.shout("go").await?;
        assert_eq!(
            changes_ticking(&mut scene, 2).await?,
            vec![
                "changed answered 0".to_owned(),
                format!("changed 768 {REGION} 2 back 0")
            ]
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn an_object_is_worn_dropped_and_worn_again_on_second_life() -> Result<(), TestError> {
        an_object_is_worn_dropped_and_worn_again(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn an_object_is_worn_dropped_and_worn_again_on_opensim() -> Result<(), TestError> {
        an_object_is_worn_dropped_and_worn_again(ImitatedGrid::OpenSim).await
    }

    /// A script that shouts every touch event it is handed, with the link
    /// number, the grab offset and the face it detects.
    const TOUCH_SOURCE: &str = "default
{
    touch_start(integer n)
    {
        llShout(0, \"start \" + (string)n + \" link \" + (string)llDetectedLinkNumber(0)
            + \" grab \" + (string)llDetectedGrab(0) + \" face \" + (string)llDetectedTouchFace(0)
            + \" group \" + (string)llDetectedGroup(0));
    }
    touch(integer n)
    {
        llShout(0, \"touch \" + (string)llDetectedGrab(0));
    }
    touch_end(integer n)
    {
        llShout(0, \"end\");
    }
}
";

    /// A script that takes no touch, and keeps its prim's touches from the
    /// root.
    const NEVER_PASS_SOURCE: &str = "default { state_entry() { llPassTouches(PASS_NEVER); } listen(integer c, string n, key i, string m) { } }";

    /// The touched box's region-local id.
    const TOUCHED: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x600);

    /// The child linked to it in [`linked_region`].
    const CHILD: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x601);

    /// The grab offset every press states.
    const OFFSET: sl_types::lsl::Vector = sl_types::lsl::Vector {
        x: 0.11,
        y: 0.22,
        z: 0.33,
    };

    /// The zero vector as a Second Life script says it.
    const ZERO: &str = "<0.00000, 0.00000, 0.00000>";

    /// The press's offset as an OpenSim script says it (only OpenSim tells
    /// a script the offset).
    const SAID_OFFSET: &str = "<0.110000, 0.220000, 0.330000>";

    /// `<x, y, z>` as `(string)` writes a vector on the grid `imitated`
    /// imitates: five decimals on Second Life; on OpenSim each component
    /// rounded to seven significant digits, then written with six decimals.
    fn said_vector(imitated: ImitatedGrid, x: f32, y: f32, z: f32) -> String {
        if imitated == ImitatedGrid::SecondLife {
            return format!("<{x:.5}, {y:.5}, {z:.5}>");
        }
        let seven = |value: f32| -> f64 {
            format!("{value:.6e}")
                .parse()
                .unwrap_or_else(|_error| f64::from(value))
        };
        format!("<{:.6}, {:.6}, {:.6}>", seven(x), seven(y), seven(z))
    }

    /// A region holding one box beside the arrival point running
    /// [`TOUCH_SOURCE`].
    fn touch_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        region_of(&[ScriptedBox {
            local_id: TOUCHED,
            source: TOUCH_SOURCE.to_owned(),
            experience: None,
        }])
    }

    /// A region holding the touch box as the root of a linkset whose child
    /// runs [`NEVER_PASS_SOURCE`].
    fn linked_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        let mut fixture = region_of(&[
            ScriptedBox {
                local_id: TOUCHED,
                source: TOUCH_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: CHILD,
                source: NEVER_PASS_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        {
            let mut child = fixture
                .world
                .object_mut(CHILD)
                .ok_or("the child is not in the region")?;
            child.parent_id = TOUCHED;
            child.motion.position = sl_types::lsl::Vector {
                x: 2.0,
                y: 0.0,
                z: 0.0,
            };
        }
        Ok(fixture)
    }

    /// A button held five ticks and a click: Second Life raises `touch` on
    /// the region's clock, once a tick here, and once for the click; OpenSim
    /// raises none with no update between. The prim carries the touch flag
    /// once its script runs. A toucher with no group touching a prim with
    /// none is of its group (`events/other-avatar`).
    async fn a_held_touch(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = touch_region()?;
        let mut scene = scene_of(imitated, region).await?;
        scene.tick(2).await?;
        let flagged = scene
            .next("the touch box flagged", |seen| match seen {
                Seen::Updated(object) if object.local_id == TOUCHED => Some(object.update_flags),
                _other => None,
            })
            .await?;
        assert_eq!(
            flagged & (sl_proto::prim_flags::SCRIPTED | sl_proto::prim_flags::HANDLE_TOUCH),
            sl_proto::prim_flags::SCRIPTED | sl_proto::prim_flags::HANDLE_TOUCH
        );

        let second_life = imitated == ImitatedGrid::SecondLife;
        let start = if second_life {
            format!("start 1 link 0 grab {ZERO} face -1 group 1")
        } else {
            format!("start 1 link 0 grab {SAID_OFFSET} face -1 group 1")
        };
        scene.press(TOUCHED).await?;
        scene.tick(5).await?;
        scene.release(TOUCHED).await?;
        scene.tick(2).await?;
        let mut held = vec![start.clone()];
        if second_life {
            held.extend(std::iter::repeat_n(format!("touch {ZERO}"), 5));
        }
        held.push("end".to_owned());
        assert_eq!(scene.touch_lines().await, held);

        scene.press(TOUCHED).await?;
        scene.release(TOUCHED).await?;
        scene.tick(2).await?;
        let mut click = vec![start];
        if second_life {
            click.push(format!("touch {ZERO}"));
        }
        click.push("end".to_owned());
        assert_eq!(scene.touch_lines().await, click);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_held_touch_on_second_life() -> Result<(), TestError> {
        a_held_touch(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_held_touch_on_opensim() -> Result<(), TestError> {
        a_held_touch(ImitatedGrid::OpenSim).await
    }

    /// What `llMapDestination` sends whoever touches the prim
    /// (`comms/map-destination`, `comms/map-rate`): Second Life states the
    /// flags, keeps the look-at, brings the height into 0 to 4096 m and sends
    /// the first place of a touch alone; OpenSim leaves the flags out and the
    /// look-at zero, and sends every place as it is.
    #[tokio::test]
    async fn a_touch_points_the_toucher_at_a_place() -> Result<(), TestError> {
        const POINTING_SOURCE: &str = "default { touch_start(integer n) { \
            llMapDestination(\"far region\", <300.0, 20.5, -30.0>, <1.0, 0.0, 0.0>); \
            llMapDestination(\"Second\", <1.0, 2.0, 3.0>, ZERO_VECTOR); \
            llSay(0, \"pointed\"); } }";
        for imitated in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let region = region_of(&[ScriptedBox {
                local_id: TOUCHED,
                source: POINTING_SOURCE.to_owned(),
                experience: None,
            }])?;
            let mut scene = scene_of(imitated, region).await?;
            scene.tick(2).await?;
            scene.press(TOUCHED).await?;
            scene.release(TOUCHED).await?;
            // Two calls of a second each.
            scene.tick(150).await?;
            let mut places = Vec::new();
            while let Some(place) = scene
                .next("a place, or the script's last word", |seen| match seen {
                    Seen::Pointed(request) => Some(Some(request)),
                    Seen::Chat(_, message) if message == "pointed" => Some(None),
                    _other => None,
                })
                .await?
            {
                places.push((
                    place.region_name.map(|name| name.to_string()),
                    (place.position.x(), place.position.y(), place.position.z()),
                    (place.look_at.x(), place.look_at.y(), place.look_at.z()),
                    place.flags.map(|flags| flags.0),
                ));
            }
            let far = Some("far region".to_owned());
            let expected = if imitated == ImitatedGrid::SecondLife {
                vec![(far, (300.0, 20.5, 0.0), (1.0, 0.0, 0.0), Some(3))]
            } else {
                vec![
                    (far, (300.0, 20.5, -30.0), (0.0, 0.0, 0.0), None),
                    (
                        Some("Second".to_owned()),
                        (1.0, 2.0, 3.0),
                        (0.0, 0.0, 0.0),
                        None,
                    ),
                ]
            };
            assert_eq!(places, expected, "on {imitated:?}");
            scene.stop();
        }
        Ok(())
    }

    /// A prim whose script has a `money` handler and no touch handler is
    /// flagged as taking money and not as taking touches, on both grids —
    /// what a viewer's pay click action needs.
    #[tokio::test]
    async fn a_money_handler_flags_the_prim_as_taking_money() -> Result<(), TestError> {
        const PAID_SOURCE: &str = "default\n{\n    money(key payer, integer amount)\n    {\n        llSay(0, \"paid\");\n    }\n}\n";
        for imitated in [ImitatedGrid::SecondLife, ImitatedGrid::OpenSim] {
            let region = region_of(&[ScriptedBox {
                local_id: TOUCHED,
                source: PAID_SOURCE.to_owned(),
                experience: None,
            }])?;
            let mut scene = scene_of(imitated, region).await?;
            scene.tick(2).await?;
            let flagged = scene
                .next("the paid box flagged", |seen| match seen {
                    Seen::Updated(object) if object.local_id == TOUCHED => {
                        Some(object.update_flags)
                    }
                    _other => None,
                })
                .await?;
            let mask = sl_proto::prim_flags::SCRIPTED
                | sl_proto::prim_flags::HANDLE_TOUCH
                | sl_proto::prim_flags::TAKES_MONEY;
            assert_eq!(
                flagged & mask,
                sl_proto::prim_flags::SCRIPTED | sl_proto::prim_flags::TAKES_MONEY,
                "on {imitated:?}"
            );
            scene.stop();
        }
        Ok(())
    }

    /// A click on a child whose script takes no touch and said `PASS_NEVER`
    /// reaches nobody on Second Life and the root on OpenSim, as link 2; a
    /// click on the root reaches it as link 1 on both.
    async fn a_touch_on_a_child(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = linked_region()?;
        let mut scene = scene_of(imitated, region).await?;
        scene.tick(2).await?;
        let grab = if imitated == ImitatedGrid::SecondLife {
            ZERO
        } else {
            SAID_OFFSET
        };
        let touch = if imitated == ImitatedGrid::SecondLife {
            vec![format!("touch {ZERO}")]
        } else {
            Vec::new()
        };
        scene.press(CHILD).await?;
        scene.release(CHILD).await?;
        scene.tick(2).await?;
        let mut told = Vec::new();
        if imitated == ImitatedGrid::OpenSim {
            told.push(format!("start 1 link 2 grab {grab} face -1 group 1"));
            told.push("end".to_owned());
        }
        assert_eq!(scene.touch_lines().await, told, "a click on the child");

        scene.press(TOUCHED).await?;
        scene.release(TOUCHED).await?;
        scene.tick(2).await?;
        let mut told = vec![format!("start 1 link 1 grab {grab} face -1 group 1")];
        told.extend(touch);
        told.push("end".to_owned());
        assert_eq!(scene.touch_lines().await, told, "a click on the root");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_touch_on_a_child_on_second_life() -> Result<(), TestError> {
        a_touch_on_a_child(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_touch_on_a_child_on_opensim() -> Result<(), TestError> {
        a_touch_on_a_child(ImitatedGrid::OpenSim).await
    }

    /// The root of [`linkset_region`], named `A`.
    const LINK_ROOT: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x800);

    /// Its first child, named `B`.
    const LINK_B: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x801);

    /// Its second child, named `C`.
    const LINK_C: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x802);

    /// The key [`region_of`] mints for the prim `local_id`.
    fn key_of(local_id: sl_proto::RegionLocalObjectId) -> uuid::Uuid {
        uuid::Uuid::from_u128((u128::from(local_id.0) << 8) | 0x5)
    }

    /// What the root's script does: on channel 7, `report` says its link
    /// number, the prim count and the names in link order and pings the other
    /// prims; `ask` asks the owner for `PERMISSION_CHANGE_LINKS`; `break 2`,
    /// `break all` and `link B` link and delink — `break all` asking the
    /// other prims to count the set first, in the same event, as `prim/link`
    /// step 7 does; and every `CHANGED_LINK` is reported.
    fn leader_source() -> String {
        format!(
            "report(string label)
{{
    integer prims = llGetNumberOfPrims();
    string said = label + \" \" + (string)llGetLinkNumber() + \"/\" + (string)prims + \":\";
    if (prims < 2)
    {{
        said += \" \" + llGetObjectName();
    }}
    else
    {{
        integer link;
        for (link = 1; link <= prims; ++link)
        {{
            said += \" \" + llGetLinkName(link);
        }}
    }}
    llShout(0, said);
}}

default
{{
    state_entry()
    {{
        llListen(7, \"\", NULL_KEY, \"\");
    }}

    listen(integer channel, string name, key id, string message)
    {{
        if (message == \"report\")
        {{
            report(\"report\");
            llMessageLinked(LINK_ALL_OTHERS, 0, \"ping\", \"\");
        }}
        else if (message == \"ask\")
        {{
            llRequestPermissions(llGetOwner(), PERMISSION_CHANGE_LINKS);
        }}
        else if (message == \"break 2\")
        {{
            llBreakLink(2);
        }}
        else if (message == \"break all\")
        {{
            llMessageLinked(LINK_ALL_OTHERS, 0, \"count\", \"\");
            llBreakAllLinks();
        }}
        else if (message == \"link B\")
        {{
            llCreateLink(\"{}\", TRUE);
        }}
    }}

    run_time_permissions(integer granted)
    {{
        llShout(0, \"granted \" + (string)granted);
    }}

    changed(integer change)
    {{
        if (change & CHANGED_LINK)
        {{
            report(\"changed\");
        }}
    }}
}}
",
            key_of(LINK_B)
        )
    }

    /// What each child's script does: says whom a link message came from, or
    /// for `count` its link number and the prim count, and its link number
    /// and the prim count at every `CHANGED_LINK`.
    const FOLLOWER_SOURCE: &str = "default
{
    link_message(integer sender, integer number, string message, key id)
    {
        if (message == \"count\")
        {
            llShout(0, \"counted \" + llGetObjectName() + \" \" + (string)llGetLinkNumber() + \"/\"
                + (string)llGetNumberOfPrims());
        }
        else
        {
            llShout(0, \"pinged \" + llGetObjectName() + \" by \" + (string)sender);
        }
    }

    changed(integer change)
    {
        if (change & CHANGED_LINK)
        {
            llShout(0, \"child \" + llGetObjectName() + \" \" + (string)llGetLinkNumber() + \"/\"
                + (string)llGetNumberOfPrims());
        }
    }
}
";

    /// A region holding a linkset of three cubes, `A` the root and `B` and `C`
    /// its children in that order, owned by the logged-in user: the root
    /// running [`leader_source`], the children [`FOLLOWER_SOURCE`].
    fn linkset_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        let follower = |local_id| ScriptedBox {
            local_id,
            source: FOLLOWER_SOURCE.to_owned(),
            experience: None,
        };
        let mut fixture = region_of(&[
            ScriptedBox {
                local_id: LINK_ROOT,
                source: leader_source(),
                experience: None,
            },
            follower(LINK_B),
            follower(LINK_C),
        ])?;
        for (local_id, name, along) in [
            (LINK_ROOT, "A", 0.0),
            (LINK_B, "B", 1.0),
            (LINK_C, "C", 2.0),
        ] {
            let mut prim = fixture
                .world
                .object_mut(local_id)
                .ok_or("a cube is not in the region")?;
            let mut record = sl_fake_grid::world::default_object_properties(&prim);
            record.name = name.to_owned();
            prim.properties = Some(record);
            if local_id != LINK_ROOT {
                prim.parent_id = LINK_ROOT;
                prim.motion.position = sl_types::lsl::Vector {
                    x: along,
                    y: 0.0,
                    z: 0.0,
                };
            }
        }
        Ok(fixture)
    }

    /// Every line said until the region falls quiet, sorted: what one step
    /// said, whichever script spoke first.
    async fn said_lines(scene: &mut Scene) -> Vec<String> {
        let mut lines = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            if let Seen::Chat(ChatType::Shout, message) = seen {
                lines.push(message);
            }
        }
        lines.sort();
        lines
    }

    /// `message` shouted on channel 7, the region ticked `ticks` times, and
    /// everything said after.
    async fn step(scene: &mut Scene, message: &str, ticks: u32) -> Result<Vec<String>, TestError> {
        scene.shout(message).await?;
        scene.tick(ticks).await?;
        Ok(said_lines(scene).await)
    }

    /// Sorted owned lines.
    fn lines(said: &[&str]) -> Vec<String> {
        let mut lines: Vec<String> = said.iter().map(|line| (*line).to_owned()).collect();
        lines.sort();
        lines
    }

    /// A scripted linkset of three reads its link numbers, names and prim
    /// count as the grids do; `LINK_ALL_OTHERS` from the root reaches exactly
    /// the two children; and, granted `PERMISSION_CHANGE_LINKS`, the root
    /// delinks a child, links it back and breaks every link, each prim
    /// hearing `CHANGED_LINK` as its grid tells it (`prim/link`) and the
    /// returning child numbered where its grid numbers a newcomer.
    async fn a_scripted_linkset(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = linkset_region()?;
        let mut scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        let _arrival = said_lines(&mut scene).await;
        let opensim = imitated == ImitatedGrid::OpenSim;

        assert_eq!(
            step(&mut scene, "report", 2).await?,
            lines(&["report 1/3: A B C", "pinged B by 1", "pinged C by 1"])
        );

        scene.shout("ask").await?;
        scene.tick(2).await?;
        let question = scene
            .next("the link question", |seen| match seen {
                Seen::Question(question) => Some(question),
                _other => None,
            })
            .await?;
        scene
            .answer(
                &question,
                sl_types::lsl::ScriptPermissions(sl_types::lsl::ScriptPermissions::CHANGE_LINKS),
            )
            .await?;
        scene.tick(2).await?;
        assert_eq!(said_lines(&mut scene).await, lines(&["granted 128"]));

        // Second Life tells the whole set; OpenSim the child it let go alone.
        let broken = step(&mut scene, "break 2", 3).await?;
        let mut told = vec!["child B 0/1"];
        if !opensim {
            told.extend(["changed 1/2: A C", "child C 2/2"]);
        }
        assert_eq!(broken, lines(&told), "llBreakLink(2)");

        // The child comes back as link 2 on both: OpenSim's script link
        // inserts (`LinkToGroup(child, true)`, `prim/link-refusals`) where
        // its viewer's link appends. The link's forced second of sleep is
        // over within fifteen ticks.
        let relinked = step(&mut scene, "link B", 15).await?;
        let told = ["changed 1/3: A B C", "child B 2/3", "child C 3/3"];
        assert_eq!(relinked, lines(&told), "llCreateLink");

        // OpenSim's root hears it once for each child it let go. The
        // children count the set after the break, though the root asked them
        // to before it and they run in the same tick: a script's link change
        // is in as the call returns, on both grids (`prim/link`).
        let all = step(&mut scene, "break all", 3).await?;
        let mut told = vec![
            "changed 0/1: A",
            "child B 0/1",
            "child C 0/1",
            "counted B 0/1",
            "counted C 0/1",
        ];
        if opensim {
            told.push("changed 0/1: A");
        }
        assert_eq!(all, lines(&told), "llBreakAllLinks");
        assert_eq!(
            step(&mut scene, "report", 2).await?,
            lines(&["report 0/1: A"])
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_scripted_linkset_on_second_life() -> Result<(), TestError> {
        a_scripted_linkset(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_scripted_linkset_on_opensim() -> Result<(), TestError> {
        a_scripted_linkset(ImitatedGrid::OpenSim).await
    }

    /// A box of three scripts — one that reports its object's script memory
    /// and counts when spoken to, one stopped, one that lowers its limit to
    /// 16 KB — beside the arrival point.
    fn counted_scripts_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        let local_id = sl_proto::RegionLocalObjectId(0x5C0);
        let id = u128::from(local_id.0) << 8;
        let key = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(id | 0x5));
        let mut fixture = sl_fake_grid::RegionFixture::new();
        fixture.world.objects.push(sl_fake_grid::world::box_prim(
            local_id,
            key,
            box_owner(),
            sl_types::lsl::Vector {
                x: 132.0,
                y: 128.0,
                z: 25.5,
            },
            sl_types::lsl::Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        ));
        let reporter = format!(
            "default
{{
    state_entry() {{ llListen({ECHO_SCRIPT_CHANNEL}, \"\", NULL_KEY, \"\"); }}
    listen(integer channel, string name, key id, string message)
    {{
        llShout(0, \"scripts \" + llList2CSV(llGetObjectDetails(llGetKey(),
            [OBJECT_SCRIPT_MEMORY, OBJECT_RUNNING_SCRIPT_COUNT, OBJECT_TOTAL_SCRIPT_COUNT,
                OBJECT_LAST_OWNER_ID, OBJECT_REZZER_KEY])));
    }}
}}
"
        );
        let idle = "default { state_entry() { } }\n".to_owned();
        let limited = "default { state_entry() { llSetMemoryLimit(16384); } }\n".to_owned();
        let mut items = Vec::new();
        let mut contents_running = Vec::new();
        for (slot, (name, source, running)) in (0_u128..).zip([
            ("Reporter", reporter, true),
            ("Stopped", idle, false),
            ("Limited", limited, true),
        ]) {
            let asset = sl_proto::AssetKey::from(uuid::Uuid::from_u128(id | 0x10 | slot));
            let item = sl_proto::TaskInventoryItem {
                item_id: sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(id | 0x20 | slot)),
                parent_task: key,
                asset_id: Some(asset),
                name: name.to_owned(),
                ..sl_fake_grid::scenario::stock_script_item()
            };
            if running {
                contents_running.push(item.item_id);
            }
            items.push(item);
            let _previous = fixture.assets.insert(asset, source.into_bytes());
        }
        let mut contents = sl_fake_grid::world::TaskInventory::stated(1, items);
        contents.running.extend(contents_running);
        fixture
            .world
            .add_task_inventory(local_id, contents)
            .map_err(|_contents| "the box is not in the region")?;
        Ok(fixture)
    }

    /// An object's script memory and running count are its scripts' as its
    /// grid reads them (`memory/object`): Second Life counts every script at
    /// its limit, running or not; OpenSim 16 KB for each running one. Its
    /// last owner is nobody on Second Life and its owner on OpenSim, and its
    /// rezzer its owner on both (`prim/identity`).
    async fn an_object_counts_its_scripts(
        imitated: ImitatedGrid,
        expected: &str,
    ) -> Result<(), TestError> {
        let region = counted_scripts_region()?;
        let mut scene = scene_of(imitated, region).await?;
        scene.tick(3).await?;
        scene.shout("count").await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("scripts ").await?, expected);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life: 64 KB, 64 KB and 16 KB; two of three
    /// running.
    #[tokio::test]
    async fn an_object_counts_its_scripts_on_second_life() -> Result<(), TestError> {
        an_object_counts_its_scripts(
            ImitatedGrid::SecondLife,
            "scripts 147456, 2, 3, 00000000-0000-0000-0000-000000000000, \
             00000000-0000-0000-0000-00000000b0c0",
        )
        .await
    }

    /// On a grid imitating OpenSim, which takes no limit: two running at
    /// 16 KB each.
    #[tokio::test]
    async fn an_object_counts_its_scripts_on_opensim() -> Result<(), TestError> {
        an_object_counts_its_scripts(
            ImitatedGrid::OpenSim,
            "scripts 32768, 2, 3, 00000000-0000-0000-0000-00000000b0c0, \
             00000000-0000-0000-0000-00000000b0c0",
        )
        .await
    }

    /// What every prim of [`changes_region`] runs: each `changed` shouted as
    /// the prim's name and the bits, and on channel 7 `allow` lets anybody
    /// drop an item into the prim.
    const REPORTER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"allow\")
        {
            llAllowInventoryDrop(TRUE);
        }
    }

    changed(integer change)
    {
        llShout(0, llGetObjectName() + \" \" + (string)change);
    }
}
";

    /// The box of [`changes_region`] somebody else owns.
    const STRANGERS: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x810);

    /// The box of [`changes_region`] the client takes, to drop it in again.
    const SPARE: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x811);

    /// A region holding the linkset of [`linkset_region`] — `A`, `B` and `C`,
    /// owned by the logged-in user — a box `D` owned by somebody else and a box
    /// `E` of the user's, every prim running [`REPORTER_SOURCE`].
    fn changes_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        let reporter = |local_id| ScriptedBox {
            local_id,
            source: REPORTER_SOURCE.to_owned(),
            experience: None,
        };
        let mut fixture = region_of(&[
            reporter(LINK_ROOT),
            reporter(LINK_B),
            reporter(LINK_C),
            reporter(STRANGERS),
            reporter(SPARE),
        ])?;
        let stranger = uuid::Uuid::from_u128(0x5_7A2A);
        for (local_id, name, along) in [
            (LINK_ROOT, "A", 0.0),
            (LINK_B, "B", 1.0),
            (LINK_C, "C", 2.0),
            (STRANGERS, "D", 0.0),
            (SPARE, "E", 0.0),
        ] {
            let mut prim = fixture
                .world
                .object_mut(local_id)
                .ok_or("a cube is not in the region")?;
            if local_id == STRANGERS {
                prim.owner_id = stranger;
            }
            let mut record = sl_fake_grid::world::default_object_properties(&prim);
            record.name = name.to_owned();
            prim.properties = Some(record);
            if matches!(local_id, LINK_B | LINK_C) {
                prim.parent_id = LINK_ROOT;
                prim.motion.position = sl_types::lsl::Vector {
                    x: along,
                    y: 0.0,
                    z: 0.0,
                };
            }
        }
        Ok(fixture)
    }

    /// Every face of a box, the default texture, tinted `color` and glowing
    /// `glow`.
    fn faces(color: [u8; 4], glow: f32) -> sl_client_tokio::TextureEntry {
        let face = sl_client_tokio::TextureFace {
            color,
            glow,
            ..sl_client_tokio::TextureFace::new(sl_types::key::TextureKey::from(
                sl_proto::DEFAULT_PRIM_TEXTURE,
            ))
        };
        sl_client_tokio::TextureEntry {
            faces: vec![face; 6],
        }
    }

    /// Everything shouted and every alert the client is told until the
    /// session falls quiet, the shouts sorted.
    async fn shouts_and_alerts(scene: &mut Scene) -> (Vec<String>, Vec<String>) {
        let mut shouts = Vec::new();
        let mut alerts = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            match seen {
                Seen::Chat(ChatType::Shout, message) => shouts.push(message),
                Seen::Alert(message) => alerts.push(message),
                _other => {}
            }
        }
        shouts.sort();
        (shouts, alerts)
    }

    /// A viewer's edits and contents changes raise `changed` in the prims each
    /// grid raises it in, with the bits it raises (`events/changed-edits`,
    /// `events/changed-contents`): a face's colour `CHANGED_COLOR` and its
    /// glow `CHANGED_TEXTURE`, each only when it changed; a resize
    /// `CHANGED_SCALE` every time, a child's heard by the root on Second Life;
    /// a move and a turn OpenSim's own 32768 alone; a shape `CHANGED_SHAPE`;
    /// a drop and a new script `CHANGED_INVENTORY`; and a drop into somebody
    /// else's prim refused — Second Life saying so — until a script there
    /// allows drops, when it raises `CHANGED_ALLOWED_DROP`.
    #[expect(
        clippy::too_many_lines,
        reason = "one step per row of the probes' tables, each a few lines"
    )]
    async fn a_viewers_changes_raise_changed(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = changes_region()?;
        let mut scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        let _arrival = said_lines(&mut scene).await;
        let opensim = imitated == ImitatedGrid::OpenSim;
        let root = sl_client_tokio::ScopedObjectId::new(scene.circuit, LINK_ROOT);
        let retexture = |texture_entry| Command::SetObjectImage {
            local_id: root,
            media_url: None,
            texture_entry,
        };
        let retextured = |event: &ServerEvent| matches!(event, ServerEvent::ObjectImageSet { .. });

        let red = scene
            .edit(retexture(faces([255, 0, 0, 255], 0.0)), retextured)
            .await?;
        assert_eq!(red, lines(&["A 2"]), "a colour");
        let again = scene
            .edit(retexture(faces([255, 0, 0, 255], 0.0)), retextured)
            .await?;
        assert_eq!(again, lines(&[]), "the same colour again");
        let glowing = scene
            .edit(retexture(faces([255, 0, 0, 255], 0.2)), retextured)
            .await?;
        assert_eq!(glowing, lines(&["A 16"]), "a glow");

        let size = |x: f32| sl_client_tokio::ObjectTransform {
            scale: Some(sl_types::lsl::Vector { x, y: x, z: x }),
            ..sl_client_tokio::ObjectTransform::default()
        };
        assert_eq!(
            scene.transform(LINK_ROOT, size(0.6)).await?,
            lines(&["A 8"]),
            "a resize"
        );
        assert_eq!(
            scene.transform(LINK_ROOT, size(0.6)).await?,
            lines(&["A 8"]),
            "a resize to the same size"
        );
        let resized_child = scene.transform(LINK_B, size(0.4)).await?;
        let heard = if opensim { "B 8" } else { "A 8" };
        assert_eq!(resized_child, lines(&[heard]), "a child's resize");

        let moved = scene
            .transform(
                LINK_ROOT,
                sl_client_tokio::ObjectTransform {
                    position: Some(sl_types::lsl::Vector {
                        x: 132.0,
                        y: 128.0,
                        z: 25.8,
                    }),
                    ..sl_client_tokio::ObjectTransform::default()
                },
            )
            .await?;
        let told: &[&str] = if opensim {
            &["A 32768", "B 32768", "B 32768", "C 32768", "C 32768"]
        } else {
            &[]
        };
        assert_eq!(moved, lines(told), "a move of the root");
        let turned = scene
            .transform(
                LINK_ROOT,
                sl_client_tokio::ObjectTransform {
                    rotation: Some(sl_types::lsl::Rotation {
                        x: 0.0,
                        y: 0.0,
                        z: 0.383,
                        s: 0.924,
                    }),
                    ..sl_client_tokio::ObjectTransform::default()
                },
            )
            .await?;
        let told: &[&str] = if opensim {
            &["B 32768", "C 32768"]
        } else {
            &[]
        };
        assert_eq!(turned, lines(told), "a turn of the root");

        let shape = sl_client_tokio::PrimShapeParams {
            path_curve: 16,
            profile_curve: 1,
            path_begin: 12_500,
            path_scale_x: 100,
            path_scale_y: 100,
            ..sl_client_tokio::PrimShapeParams::default()
        };
        let reshaped = scene
            .edit(
                Command::SetObjectShape {
                    local_id: sl_client_tokio::ScopedObjectId::new(scene.circuit, LINK_B),
                    shape,
                },
                |event| matches!(event, ServerEvent::ObjectShapeSet { .. }),
            )
            .await?;
        assert_eq!(reshaped, lines(&["B 4"]), "a shape");

        let made = scene
            .edit(
                Command::RezScript {
                    target: sl_client_tokio::ScopedObjectId::new(scene.circuit, LINK_C),
                    params: Box::new(sl_client_tokio::RezScriptParams {
                        group_id: None,
                        enabled: false,
                        item: sl_client_tokio::RestoreItem::new_script(
                            box_owner(),
                            sl_types::key::ObjectKey::from(key_of(LINK_C)),
                            "New Script",
                            uuid::Uuid::from_u128(0x5C),
                        ),
                    }),
                },
                |event| matches!(event, ServerEvent::RezScript { .. }),
            )
            .await?;
        assert_eq!(made, lines(&["C 1"]), "a new script");

        // The spare box taken, to be dropped in again.
        let objects = scene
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
            .ok_or("the account has no Objects folder")?;
        scene
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, SPARE)],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(objects),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x7B)),
                group_id: None,
            })
            .await?;
        let spare = scene
            .next("the taken item", |seen| match seen {
                Seen::Filed(item) => Some(item),
                _other => None,
            })
            .await?;
        scene.tick(2).await?;
        let _taken = said_lines(&mut scene).await;
        let drop_into = |local_id: sl_proto::RegionLocalObjectId, circuit| {
            let task = sl_types::key::ObjectKey::from(key_of(local_id));
            sl_client_tokio::RestoreItem::for_task_drop(&spare, task, uuid::Uuid::from_u128(0xD0))
                .map(|item| Command::UpdateTaskInventory {
                    target: sl_client_tokio::ScopedObjectId::new(circuit, local_id),
                    key: sl_client_tokio::TaskInventoryKey::Item,
                    item: Box::new(item),
                })
        };
        let dropped =
            |event: &ServerEvent| matches!(event, ServerEvent::UpdateTaskInventory { .. });
        let own = scene
            .edit(drop_into(LINK_ROOT, scene.circuit)?, dropped)
            .await?;
        assert_eq!(own, lines(&["A 1"]), "a drop into the owner's prim");

        scene
            .send(drop_into(STRANGERS, scene.circuit)?, dropped)
            .await?;
        scene.tick(2).await?;
        let (refused, told) = shouts_and_alerts(&mut scene).await;
        assert_eq!(refused, lines(&[]), "a drop into somebody else's prim");
        let alerts: &[&str] = if opensim {
            &[]
        } else {
            &["Unable to edit this!"]
        };
        assert_eq!(told, lines(alerts), "what a refused drop is told");

        scene.shout("allow").await?;
        scene.tick(2).await?;
        let _allowed = said_lines(&mut scene).await;
        let let_in = scene
            .edit(drop_into(STRANGERS, scene.circuit)?, dropped)
            .await?;
        assert_eq!(let_in, lines(&["D 64"]), "a drop it allows");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_viewers_changes_raise_changed_on_second_life() -> Result<(), TestError> {
        a_viewers_changes_raise_changed(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_viewers_changes_raise_changed_on_opensim() -> Result<(), TestError> {
        a_viewers_changes_raise_changed(ImitatedGrid::OpenSim).await
    }

    /// A script that lets anything be dropped into its prim and takes
    /// touches: two of the prim's flags, both set in the tick it starts.
    const DROP_AND_TOUCH_SOURCE: &str =
        "default { state_entry() { llAllowInventoryDrop(TRUE); } touch_start(integer n) { } }";

    /// The box [`DROP_AND_TOUCH_SOURCE`] runs in.
    const FLAGGED: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x900);

    /// What a tick changed in a prim reaches the viewer as one update: the
    /// script's drop flag and the region's touch and scripted flags, set in
    /// the same tick, arrive in a single full `ObjectUpdate` rather than one
    /// per change.
    async fn one_tick_is_one_update(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: FLAGGED,
            source: DROP_AND_TOUCH_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, region).await?;
        scene
            .next("the box", |seen| match seen {
                Seen::Added(local_id) if local_id == FLAGGED => Some(()),
                _other => None,
            })
            .await?;
        scene.tick(3).await?;
        let mut told = Vec::new();
        let mut flags = None;
        let _quiet = tokio::time::timeout(QUIET, async {
            while let Some(seen) = scene.seen.recv().await {
                match seen {
                    Seen::Stream(form, ids) if ids.contains(&FLAGGED) => told.push(form),
                    Seen::Updated(object) if object.local_id == FLAGGED => {
                        flags = Some(object.update_flags);
                    }
                    _other => {}
                }
            }
        })
        .await;
        assert_eq!(told, vec![sl_proto::ObjectUpdateForm::Full]);
        let wanted = sl_proto::prim_flags::ALLOW_INVENTORY_DROP
            | sl_proto::prim_flags::SCRIPTED
            | sl_proto::prim_flags::HANDLE_TOUCH;
        assert_eq!(flags.map(|flags| flags & wanted), Some(wanted));
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn one_tick_is_one_update_on_second_life() -> Result<(), TestError> {
        one_tick_is_one_update(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn one_tick_is_one_update_on_opensim() -> Result<(), TestError> {
        one_tick_is_one_update(ImitatedGrid::OpenSim).await
    }

    /// A script that, told `go` on the echo channel, moves its prim half a
    /// metre east five times, and told `sink`, tries to take it 20 m down
    /// and shouts where it ended up.
    fn mover_source() -> String {
        format!(
            "default {{
    state_entry() {{ llListen({ECHO_SCRIPT_CHANNEL}, \"\", NULL_KEY, \"\"); }}
    listen(integer channel, string name, key id, string message) {{
        if (message == \"go\") {{
            integer i;
            for (i = 0; i < 5; ++i) {{ llSetPos(llGetPos() + <0.5, 0.0, 0.0>); }}
        }} else if (message == \"sink\") {{
            llSetPos(llGetPos() - <0.0, 0.0, 20.0>);
            llShout(0, \"at \" + (string)llGetPos());
        }}
    }}
}}"
        )
    }

    /// The box [`mover_source`] runs in.
    const MOVER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x901);

    /// A script moving its prim every tick — `llSetPos` costs it 0.2 s, the
    /// region's step here — reaches the viewer as one terse update a tick
    /// and no full update, ending where the moves took it; and a move into
    /// the ground stops on it.
    async fn a_moving_prim_goes_out_terse(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: MOVER,
            source: mover_source(),
            experience: None,
        }])?;
        let mut scene = scene_stepped(imitated, region, Duration::from_millis(200)).await?;
        scene
            .next("the box", |seen| match seen {
                Seen::Added(local_id) if local_id == MOVER => Some(()),
                _other => None,
            })
            .await?;
        // The script starting flags its prim: that full update first.
        scene.tick(3).await?;
        while let Ok(Some(_seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {}

        scene.shout("go").await?;
        scene.tick(7).await?;
        let mut told = Vec::new();
        let mut at = None;
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            match seen {
                Seen::Stream(form, ids) if ids.contains(&MOVER) => told.push(form),
                Seen::Updated(object) if object.local_id == MOVER => {
                    let position = &object.motion.position;
                    at = Some(format!(
                        "{:.2} {:.2} {:.2}",
                        position.x, position.y, position.z
                    ));
                }
                _other => {}
            }
        }
        assert_eq!(told, vec![sl_proto::ObjectUpdateForm::Terse; 5]);
        assert_eq!(at.as_deref(), Some("134.50 128.00 25.50"));

        scene.shout("sink").await?;
        scene.tick(3).await?;
        let ended = scene
            .next("where the sunk box ended", |seen| match seen {
                Seen::Chat(ChatType::Shout, message) if message.starts_with("at ") => Some(message),
                _other => None,
            })
            .await?;
        assert_eq!(
            ended,
            format!("at {}", said_vector(imitated, 134.5, 128.0, 25.0))
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_moving_prim_goes_out_terse_on_second_life() -> Result<(), TestError> {
        a_moving_prim_goes_out_terse(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_moving_prim_goes_out_terse_on_opensim() -> Result<(), TestError> {
        a_moving_prim_goes_out_terse(ImitatedGrid::OpenSim).await
    }

    /// A script that, told `dress` on the echo channel, sets its prim's
    /// colour, hover text, size, light, particles and texture animation in
    /// one rule list; told `read`, shouts its first face's colour and its
    /// size as `llGetPrimitiveParams` reads them; and shouts every `changed`.
    fn dresser_source() -> String {
        format!(
            "default {{
    state_entry() {{ llListen({ECHO_SCRIPT_CHANNEL}, \"\", NULL_KEY, \"\"); }}
    listen(integer channel, string name, key id, string message) {{
        if (message == \"dress\") {{
            llSetLinkPrimitiveParamsFast(LINK_THIS, [PRIM_COLOR, 0, <0.5, 0.0, 0.0>, 1.0,
                PRIM_TEXT, \"hello\", <1.0, 1.0, 1.0>, 1.0, PRIM_SIZE, <2.0, 1.0, 1.0>,
                PRIM_POINT_LIGHT, TRUE, <1.0, 1.0, 0.0>, 1.0, 10.0, 0.5]);
            llParticleSystem([PSYS_PART_MAX_AGE, 2.0, PSYS_SRC_BURST_RATE, 0.5]);
            llSetTextureAnim(ANIM_ON | LOOP, ALL_SIDES, 2, 2, 0.0, 4.0, 1.0);
        }} else if (message == \"read\") {{
            llShout(0, \"color \" + llList2CSV(llGetPrimitiveParams([PRIM_COLOR, 0, PRIM_SIZE])));
        }}
    }}
    changed(integer change) {{ llShout(0, \"changed \" + (string)change); }}
}}"
        )
    }

    /// The box [`dresser_source`] runs in.
    const DRESSER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x902);

    /// A script's rule list reaches the viewer as the prim's update — its
    /// first face tinted, its text, its size, its light, its particles and
    /// its texture animation — and raises `changed` as the grid does: one
    /// event for colour and size on Second Life, one each on OpenSim. The
    /// script reads its colour back as the grid stores it (0.5, a byte's
    /// 0.498039 on OpenSim); a viewer's retexture since is what it reads
    /// next, the record no longer what the script wrote.
    async fn a_script_dresses_its_prim(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: DRESSER,
            source: dresser_source(),
            experience: None,
        }])?;
        let mut scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene
            .next("the box", |seen| match seen {
                Seen::Added(local_id) if local_id == DRESSER => Some(()),
                _other => None,
            })
            .await?;
        scene.tick(2).await?;
        while let Ok(Some(_seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {}
        let opensim = imitated == ImitatedGrid::OpenSim;

        scene.shout("dress").await?;
        scene.tick(3).await?;
        let mut dressed = None;
        let mut said = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            match seen {
                Seen::Updated(object) if object.local_id == DRESSER => dressed = Some(object),
                Seen::Chat(ChatType::Shout, message) => said.push(message),
                _other => {}
            }
        }
        let dressed = dressed.ok_or("the dressed box was never sent")?;
        let entry = sl_proto::decode_texture_entry(&dressed.texture_entry, 6);
        let first = entry.faces.first().map(|face| face.color);
        let red = if opensim { 127 } else { 128 };
        assert_eq!(first, Some([red, 0, 0, 255]), "the first face's colour");
        assert_eq!(dressed.text, "hello");
        assert_eq!(dressed.text_color, [255, 255, 255, 0], "opaque white text");
        assert_eq!(
            dressed.scale,
            sl_types::lsl::Vector {
                x: 2.0,
                y: 1.0,
                z: 1.0
            }
        );
        assert!(dressed.extra.light.is_some(), "the light");
        assert!(!dressed.particle_system.is_empty(), "the particles");
        assert_eq!(
            dressed
                .texture_animation
                .map(|anim| (anim.mode, anim.size_x, anim.size_y)),
            Some((3, 2, 2)),
            "the texture animation"
        );
        let changed = if opensim {
            lines(&["changed 2", "changed 8"])
        } else {
            lines(&["changed 10"])
        };
        said.sort();
        assert_eq!(said, changed, "what the rule list raised");

        // `llGetPrimitiveParams` costs 0.2 s: its shout comes on the third tick.
        let read = step(&mut scene, "read", 4).await?;
        let colour = if opensim {
            "color <0.498039, 0.000000, 0.000000>, 1.000000, <2.000000, 1.000000, 1.000000>"
        } else {
            "color <0.500000, 0.000000, 0.000000>, 1.000000, <2.000000, 1.000000, 1.000000>"
        };
        assert_eq!(read, lines(&[colour]));

        let local_id = sl_client_tokio::ScopedObjectId::new(scene.circuit, DRESSER);
        let _retextured = scene
            .edit(
                Command::SetObjectImage {
                    local_id,
                    media_url: None,
                    texture_entry: faces([0, 0, 255, 255], 0.0),
                },
                |event| matches!(event, ServerEvent::ObjectImageSet { .. }),
            )
            .await?;
        // `llGetPrimitiveParams` costs 0.2 s: its shout comes on the third tick.
        let read = step(&mut scene, "read", 4).await?;
        assert_eq!(
            read,
            lines(&[
                "color <0.000000, 0.000000, 1.000000>, 1.000000, <2.000000, 1.000000, 1.000000>"
            ])
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_dresses_its_prim_on_second_life() -> Result<(), TestError> {
        a_script_dresses_its_prim(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_dresses_its_prim_on_opensim() -> Result<(), TestError> {
        a_script_dresses_its_prim(ImitatedGrid::OpenSim).await
    }

    /// A script that, granted `PERMISSION_DEBIT` by its owner, pays on
    /// channel 7: `self` its owner L$ 1, `nobody` a key that is nobody's,
    /// `much` its owner more than anybody holds — saying each
    /// `transaction_result` to its owner.
    const PAYING_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string speaker, key id, string message)
    {
        if (message == \"ask\")
        {
            llRequestPermissions(llGetOwner(), PERMISSION_DEBIT);
        }
        else if (message == \"self\")
        {
            llTransferLindenDollars(llGetOwner(), 1);
        }
        else if (message == \"nobody\")
        {
            llTransferLindenDollars(\"6a0b4c3e-0000-4000-8000-00000000beef\", 1);
        }
        else if (message == \"much\")
        {
            llTransferLindenDollars(llGetOwner(), 1000000000);
        }
    }

    transaction_result(key id, integer success, string data)
    {
        llOwnerSay(\"result \" + (string)success + \" \" + data);
    }
}
";

    /// What the owner heard until the region fell quiet, sorted: each
    /// `transaction_result` the script said, and each balance reply as its
    /// type, whether it succeeded and its description, the owner's key put
    /// as `<owner>`.
    async fn paid_out(scene: &mut Scene) -> Vec<String> {
        let owner = box_owner().uuid().to_string();
        let mut heard = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            match seen {
                Seen::Chat(_, message) if message.starts_with("result ") => {
                    heard.push(message.replace(&owner, "<owner>"));
                }
                Seen::Money(balance) => heard.push(format!(
                    "balance {} {} {:?}",
                    balance
                        .transaction
                        .as_ref()
                        .map_or(0, |transaction| transaction.transaction_type),
                    if balance.success { "ok" } else { "failed" },
                    balance.description
                )),
                _other => {}
            }
        }
        heard.sort();
        heard
    }

    /// A script's payment moves L$ through the grid's ledger as each grid
    /// was measured to (`book/src/gridspec/lsl.md` § Giving money): on Second
    /// Life a payment to its owner is two balance replies of type 5009, one to
    /// nobody and one beyond the balance a failed reply and a refusal; on
    /// OpenSim nothing moves, nobody is told, and only the payee that is
    /// nobody's is refused.
    async fn a_script_pays_out(imitated: ImitatedGrid) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0x900),
            source: PAYING_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_with(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        let question = scene.ask("ask").await?;
        scene.answer(&question, question.permissions).await?;
        scene.tick(2).await?;
        let second_life = imitated == ImitatedGrid::SecondLife;

        scene.shout("self").await?;
        scene.tick(3).await?;
        let paid = paid_out(&mut scene).await;
        let expected = if second_life {
            lines(&[
                "balance 5009 ok \"Test User paid you L$1.\"",
                "balance 5009 ok \"You paid Test User L$1.\"",
                "result 1 <owner>,1",
            ])
        } else {
            lines(&["result 1 <owner>,1"])
        };
        assert_eq!(paid, expected, "a payment to the owner");

        scene.shout("nobody").await?;
        scene.tick(3).await?;
        let paid = paid_out(&mut scene).await;
        let mut expected = lines(&["result 0 LINDENDOLLAR_ENTITYDOESNOTEXIST"]);
        if second_life {
            expected.insert(
                0,
                format!("balance 5009 failed {:?}", sl_fake_grid::money::NOBODY_TEXT),
            );
        }
        assert_eq!(paid, expected, "a payment to nobody");

        scene.shout("much").await?;
        scene.tick(3).await?;
        let paid = paid_out(&mut scene).await;
        let expected = if second_life {
            lines(&[
                "balance 5009 failed \"Insufficient funds.\"",
                "result 0 LINDENDOLLAR_INSUFFICIENTFUNDS",
            ])
        } else {
            lines(&["result 1 <owner>,1000000000"])
        };
        assert_eq!(paid, expected, "a payment beyond the balance");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_pays_out_on_second_life() -> Result<(), TestError> {
        a_script_pays_out(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_pays_out_on_opensim() -> Result<(), TestError> {
        a_script_pays_out(ImitatedGrid::OpenSim).await
    }

    /// A script that shouts each `changed(CHANGED_OWNER)` it hears.
    const OWNER_WATCH_SOURCE: &str = "default
{
    changed(integer change)
    {
        if (change & CHANGED_OWNER)
        {
            llShout(0, \"owner changed\");
        }
    }
}
";

    /// A scripted box of somebody else's, set for sale as the original for
    /// L$ 0, is bought by the client: it is the client's, and its script
    /// hears `changed(CHANGED_OWNER)` once on Second Life and three times on
    /// OpenSim (`events/changed-owner`).
    async fn a_bought_original_tells_its_scripts(imitated: ImitatedGrid) -> Result<(), TestError> {
        let ware = sl_proto::RegionLocalObjectId(0x910);
        let mut region = region_of(&[ScriptedBox {
            local_id: ware,
            source: OWNER_WATCH_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut object = region
            .world
            .objects
            .get_mut(ware)
            .ok_or("the box is not in the region")?;
        let mut properties = sl_fake_grid::world::default_object_properties(&object);
        properties.sale_type = sl_proto::SaleType::Original.to_code();
        properties.sale_price = Some(sl_types::money::LindenAmount(0));
        object.properties = Some(properties);
        drop(object);
        let mut scene = scene_of(imitated, region).await?;
        scene.tick(2).await?;
        let _quiet = said_lines(&mut scene).await;

        scene
            .send(
                Command::BuyObject {
                    scope: None,
                    group_id: sl_types::key::GroupKey::from(uuid::Uuid::nil()),
                    category_id: uuid::Uuid::nil(),
                    objects: vec![sl_proto::ObjectBuyItem {
                        local_id: ware,
                        sale_type: sl_proto::SaleType::Original,
                        sale_price: sl_types::money::LindenAmount(0),
                    }],
                },
                |event| matches!(event, ServerEvent::BuyObject { .. }),
            )
            .await?;
        scene.tick(3).await?;
        let said = said_lines(&mut scene).await;
        let times = if imitated == ImitatedGrid::SecondLife {
            1
        } else {
            3
        };
        assert_eq!(said, vec!["owner changed".to_owned(); times]);
        let owner = scene
            .agent
            .with_world(|world, _sim| world.properties_of(ware).map(|properties| properties.owner))
            .await;
        assert_eq!(
            owner,
            Some(sl_types::key::OwnerKey::Agent(scene.agent.agent_id()))
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_bought_original_tells_its_scripts_on_second_life() -> Result<(), TestError> {
        a_bought_original_tells_its_scripts(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_bought_original_tells_its_scripts_on_opensim() -> Result<(), TestError> {
        a_bought_original_tells_its_scripts(ImitatedGrid::OpenSim).await
    }

    /// A script that asks its owner for `PERMISSION_CHANGE_LINKS` when told
    /// `ask` on channel 7, shouts what it got, and shouts each `changed` it
    /// hears with whether its owner is then its object's group and the
    /// permissions it then holds and whom from.
    const DEED_WATCH_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        llRequestPermissions(llGetOwner(), PERMISSION_CHANGE_LINKS);
    }

    run_time_permissions(integer perms)
    {
        llShout(0, \"granted \" + (string)perms);
    }

    changed(integer change)
    {
        key group = llList2Key(llGetObjectDetails(llGetKey(), [OBJECT_GROUP]), 0);
        llShout(0, \"changed \" + (string)change + \" owner_is_group=\"
            + (string)(llGetOwner() == group) + \" perms=\" + (string)llGetPermissions()
            + \" from=\" + (string)llGetPermissionsKey());
    }
}
";

    /// The client's scripted box, its script granted `PERMISSION_CHANGE_LINKS`
    /// by the client, is set to a group the client founded, shared with it
    /// and deeded to it: the group owns it, and its script hears
    /// `changed(CHANGED_OWNER)` once, with the group already its owner and
    /// the grant gone, on both grids (`events/changed-deed`).
    async fn a_deeded_object_tells_its_scripts(imitated: ImitatedGrid) -> Result<(), TestError> {
        let deeded = sl_proto::RegionLocalObjectId(0x920);
        let group = sl_types::key::GroupKey::from(uuid::Uuid::from_u128(0x6A0));
        let region = region_of(&[ScriptedBox {
            local_id: deeded,
            source: DEED_WATCH_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut account = AccountConfig::new("Test", "User", "password");
        account.agent_id = Some(box_owner());
        let mut scene = scene_grouped(
            imitated,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            account,
            Vec::new(),
            vec![sl_fake_grid::GroupConfig {
                group_id: group,
                name: "Deed Group".to_owned(),
                charter: String::new(),
                founder: ("Test".to_owned(), "User".to_owned()),
                members: Vec::new(),
            }],
        )
        .await?;
        scene.tick(2).await?;
        let _quiet = said_lines(&mut scene).await;

        let question = scene.ask("ask").await?;
        scene
            .answer(&question, sl_types::lsl::ScriptPermissions(0x80))
            .await?;
        scene.tick(2).await?;
        assert_eq!(said_lines(&mut scene).await, vec!["granted 128".to_owned()]);

        let local_ids = vec![sl_client_tokio::ScopedObjectId::new(scene.circuit, deeded)];
        scene
            .send(
                Command::SetObjectGroup {
                    local_ids: local_ids.clone(),
                    group_id: group,
                },
                |event| matches!(event, ServerEvent::ObjectGroupSet { .. }),
            )
            .await?;
        scene
            .send(
                Command::SetObjectPermissions {
                    local_ids: local_ids.clone(),
                    field: sl_proto::PermissionField::Group,
                    set: true,
                    mask: sl_proto::Permissions::MOVE
                        | sl_proto::Permissions::MODIFY
                        | sl_proto::Permissions::COPY,
                },
                |event| matches!(event, ServerEvent::ObjectPermissionsSet { .. }),
            )
            .await?;
        scene.tick(2).await?;
        assert_eq!(
            said_lines(&mut scene).await,
            Vec::<String>::new(),
            "setting the group and sharing raise nothing"
        );

        scene
            .send(
                Command::DeedObjectsToGroup {
                    local_ids,
                    group_id: group,
                },
                |event| matches!(event, ServerEvent::ObjectOwnerSet { .. }),
            )
            .await?;
        scene.tick(3).await?;
        assert_eq!(
            said_lines(&mut scene).await,
            vec![
                "changed 128 owner_is_group=1 perms=0 from=00000000-0000-0000-0000-000000000000"
                    .to_owned()
            ]
        );
        let owner = scene
            .agent
            .with_world(|world, _sim| {
                world
                    .properties_of(deeded)
                    .map(|properties| properties.owner)
            })
            .await;
        assert_eq!(owner, Some(sl_types::key::OwnerKey::Group(group)));
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_deeded_object_tells_its_scripts_on_second_life() -> Result<(), TestError> {
        a_deeded_object_tells_its_scripts(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_deeded_object_tells_its_scripts_on_opensim() -> Result<(), TestError> {
        a_deeded_object_tells_its_scripts(ImitatedGrid::OpenSim).await
    }

    /// The rezzer of [`a_prim_reads_rezzes_from_and_changes_its_contents`]:
    /// on channel 7 it reads its notecard, rezzes its child or removes the
    /// notecard, and says what came of each.
    const REZZER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
        llListen(-5, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (channel == -5)
        {
            llShout(0, \"heard \" + message);
        }
        else if (message == \"read\")
        {
            llGetNumberOfNotecardLines(\"Lines\");
            llGetNotecardLine(\"Lines\", 0);
            llGetNotecardLine(\"Lines\", 1);
        }
        else if (message == \"rez\")
        {
            llRezObject(llGetInventoryName(INVENTORY_OBJECT, 0), llGetPos() + <0.0, 0.0, 1.0>, ZERO_VECTOR, ZERO_ROTATION, 42);
        }
        else if (message == \"remove\")
        {
            llRemoveInventory(\"Lines\");
            llShout(0, \"notecards \" + (string)llGetInventoryNumber(INVENTORY_NOTECARD));
        }
    }

    dataserver(key request, string data)
    {
        llShout(0, \"data \" + data);
    }

    object_rez(key child)
    {
        string rezzer = llList2String(llGetObjectDetails(child, [OBJECT_REZZER_KEY]), 0);
        llShout(0, \"object_rez mine=\" + (string)(rezzer == (string)llGetKey()));
    }
}
";

    /// The script of the child the rezzer rezzes: it tells the rezzer the
    /// start parameter it was given, and whether it stands still.
    const CHILD_SOURCE: &str = "default
{
    on_rez(integer start)
    {
        llShout(-5, \"child \" + (string)start + \" \" + (string)llGetStartParameter()
            + \" still \" + (string)(llGetVel() == ZERO_VECTOR));
    }
}
";

    /// The rezzer's region-local id.
    const REZZER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x900);

    /// The child's region-local id, before it is taken.
    const REZZED_BOX: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x901);

    /// What the client is told is shouted, in order, until the region falls
    /// quiet.
    async fn shouted(scene: &mut Scene) -> Vec<String> {
        let mut lines = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            if let Seen::Chat(ChatType::Shout, message) = seen {
                lines.push(message);
            }
        }
        lines
    }

    /// A scripted prim reads a notecard over the dataserver, rezzes an
    /// object out of its contents with a start parameter its script gets,
    /// hears of the rez before what the child tells it, and removes the notecard,
    /// which the client is sent the prim again for — on a grid imitating
    /// `imitated`. The object it rezzes is a scripted box the client took
    /// and dropped into it, so the child comes back with its script.
    async fn a_prim_reads_rezzes_from_and_changes_its_contents(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut fixture = region_of(&[
            ScriptedBox {
                local_id: REZZER,
                source: REZZER_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: REZZED_BOX,
                source: CHILD_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        let rezzer_key = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(
            (u128::from(REZZER.0) << 8) | 0x5,
        ));
        let notecard = sl_proto::AssetKey::from(uuid::Uuid::from_u128(0x4E07));
        let body = sl_notecard::Notecard {
            source_version: sl_notecard::NotecardVersion::V2,
            items: Vec::new(),
            text: "first\nsecond\n".to_owned(),
        }
        .encode();
        let _previous = fixture.assets.insert(notecard, body);
        fixture
            .world
            .objects
            .contents_mut(REZZER)
            .ok_or("the rezzer holds nothing")?
            .write(sl_proto::TaskInventoryItem {
                item_id: sl_types::key::InventoryKey::from(uuid::Uuid::from_u128(0x4E08)),
                parent_task: rezzer_key,
                asset_id: Some(notecard),
                asset_type: sl_proto::AssetType::Notecard,
                inv_type: sl_proto::InventoryType::Notecard,
                name: "Lines".to_owned(),
                ..sl_fake_grid::scenario::stock_script_item()
            });
        let mut scene = scene_with(
            imitated,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;

        scene.shout("read").await?;
        scene.tick(10).await?;
        let counted = if imitated == ImitatedGrid::SecondLife {
            "data 3"
        } else {
            "data 2"
        };
        assert_eq!(
            shouted(&mut scene).await,
            vec![counted, "data first", "data second"],
            "a notecard read over the dataserver, in order"
        );

        // The child box taken, and dropped into the rezzer.
        let objects = scene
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
            .ok_or("the account has no Objects folder")?;
        scene
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    scene.circuit,
                    REZZED_BOX,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(objects),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x7C)),
                group_id: None,
            })
            .await?;
        let taken = scene
            .next("the taken item", |seen| match seen {
                Seen::Filed(item) => Some(item),
                _other => None,
            })
            .await?;
        let drop = sl_client_tokio::RestoreItem::for_task_drop(
            &taken,
            rezzer_key,
            uuid::Uuid::from_u128(0xD1),
        )?;
        scene
            .send(
                Command::UpdateTaskInventory {
                    target: sl_client_tokio::ScopedObjectId::new(scene.circuit, REZZER),
                    key: sl_client_tokio::TaskInventoryKey::Item,
                    item: Box::new(drop),
                },
                |event| matches!(event, ServerEvent::UpdateTaskInventory { .. }),
            )
            .await?;
        scene.tick(2).await?;
        let _dropped = shouted(&mut scene).await;

        scene.shout("rez").await?;
        scene.tick(10).await?;
        assert_eq!(
            shouted(&mut scene).await,
            vec!["object_rez mine=1", "heard child 42 42 still 1"],
            "the rezzer hears of the rez first, the child its start parameter"
        );

        scene.shout("remove").await?;
        scene.tick(2).await?;
        let sent_again = scene
            .next("the rezzer sent again", |seen| match seen {
                Seen::Updated(object) if object.local_id == REZZER => Some(()),
                _other => None,
            })
            .await
            .is_ok();
        assert!(sent_again, "the prim is sent again for the removal");
        let serial = scene
            .agent
            .with_world(|world, _sim| world.objects.contents(REZZER).map(|held| held.serial))
            .await;
        assert!(serial.is_some_and(|serial| serial > 1), "the serial moved");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_prim_reads_rezzes_from_and_changes_its_contents_on_second_life()
    -> Result<(), TestError> {
        a_prim_reads_rezzes_from_and_changes_its_contents(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_prim_reads_rezzes_from_and_changes_its_contents_on_opensim() -> Result<(), TestError>
    {
        a_prim_reads_rezzes_from_and_changes_its_contents(ImitatedGrid::OpenSim).await
    }

    /// The rezzer of [`an_object_keeps_the_moment_it_was_made`]: on channel 7
    /// it says its own `OBJECT_REZ_TIME` or rezzes its child, and passes on
    /// what the child says on channel -5.
    const MADE_REZZER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
        llListen(-5, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (channel == -5)
        {
            llShout(0, \"child \" + message);
        }
        else if (message == \"made\")
        {
            llShout(0, \"made \" + llList2String(llGetObjectDetails(llGetKey(), [36]), 0));
        }
        else if (message == \"rez\")
        {
            llRezObject(llGetInventoryName(INVENTORY_OBJECT, 0), llGetPos() + <0.0, 0.0, 1.0>, ZERO_VECTOR, ZERO_ROTATION, 1);
        }
    }
}
";

    /// The child of [`an_object_keeps_the_moment_it_was_made`]: rezzed, it
    /// tells the rezzer its `OBJECT_REZ_TIME`, then rescales itself and how
    /// many ticks its bounding box took to show it.
    const MADE_CHILD_SOURCE: &str = "default
{
    on_rez(integer start)
    {
        llShout(-5, \"made \" + llList2String(llGetObjectDetails(llGetKey(), [36]), 0));
        llSetScale(<2.0, 1.0, 1.0>);
        integer polls;
        while (llList2Vector(llGetBoundingBox(llGetKey()), 1) != <1.0, 0.5, 0.5> && polls < 100)
        {
            llSleep(0.01);
            ++polls;
        }
        llShout(-5, \"polls \" + (string)polls);
    }
}
";

    /// The `OBJECT_REZ_TIME` (code 36, which OpenSim does not name) of a
    /// prim is the moment its object was made, in the form each grid writes
    /// it — six digits of the second on Second Life, none on OpenSim — a
    /// fixture's the region's start; and a take
    /// keeps it, so an object rezzed from a prim's contents seconds later
    /// reads the moment it was first made, not its rez (`prim/box-beat`). On
    /// Second Life the rezzed prim's box counts its first catch-up from its
    /// rez: a rescale straight after it waits out the second (ten ticks of
    /// this region's), on OpenSim it shows at once — on a grid imitating
    /// `imitated`.
    async fn an_object_keeps_the_moment_it_was_made(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[
            ScriptedBox {
                local_id: REZZER,
                source: MADE_REZZER_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: REZZED_BOX,
                source: MADE_CHILD_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        let rezzer_key = sl_types::key::ObjectKey::from(uuid::Uuid::from_u128(
            (u128::from(REZZER.0) << 8) | 0x5,
        ));
        let mut scene = scene_with(
            imitated,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;

        scene.shout("made").await?;
        scene.tick(2).await?;
        let said = shouted(&mut scene).await;
        let made = said
            .first()
            .and_then(|line| line.strip_prefix("made "))
            .ok_or_else(|| format!("no rez time in {said:?}"))?
            .to_owned();
        let width = if imitated == ImitatedGrid::SecondLife {
            "2026-11-08T13:52:23.319659Z".len()
        } else {
            "2026-11-08T13:52:23Z".len()
        };
        assert_eq!(made.len(), width, "{made} in the grid's form");
        assert!(made.ends_with('Z'), "{made}");

        // The child box taken, and dropped into the rezzer.
        let objects = scene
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
            .ok_or("the account has no Objects folder")?;
        scene
            .commands
            .send(Command::DerezObjects {
                local_ids: vec![sl_client_tokio::ScopedObjectId::new(
                    scene.circuit,
                    REZZED_BOX,
                )],
                destination: sl_client_tokio::DeRezDestination::TakeIntoAgentInventory(objects),
                transaction_id: sl_client_tokio::TransactionId::from(uuid::Uuid::from_u128(0x7D)),
                group_id: None,
            })
            .await?;
        let taken = scene
            .next("the taken item", |seen| match seen {
                Seen::Filed(item) => Some(item),
                _other => None,
            })
            .await?;
        let drop = sl_client_tokio::RestoreItem::for_task_drop(
            &taken,
            rezzer_key,
            uuid::Uuid::from_u128(0xD2),
        )?;
        scene
            .send(
                Command::UpdateTaskInventory {
                    target: sl_client_tokio::ScopedObjectId::new(scene.circuit, REZZER),
                    key: sl_client_tokio::TaskInventoryKey::Item,
                    item: Box::new(drop),
                },
                |event| matches!(event, ServerEvent::UpdateTaskInventory { .. }),
            )
            .await?;
        // Three seconds on, so a rez time read off the rez would differ.
        scene.tick(30).await?;
        let _dropped = shouted(&mut scene).await;

        scene.shout("rez").await?;
        scene.tick(20).await?;
        let polls = if imitated == ImitatedGrid::SecondLife {
            "child polls 9"
        } else {
            "child polls 0"
        };
        assert_eq!(
            shouted(&mut scene).await,
            vec![format!("child made {made}"), polls.to_owned()],
            "the child reads the moment it was made, and its box catches up as its grid's does"
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn an_object_keeps_the_moment_it_was_made_on_second_life() -> Result<(), TestError> {
        an_object_keeps_the_moment_it_was_made(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn an_object_keeps_the_moment_it_was_made_on_opensim() -> Result<(), TestError> {
        an_object_keeps_the_moment_it_was_made(ImitatedGrid::OpenSim).await
    }

    /// The sensing box of [`a_prim_senses_the_avatar_and_casts_at_its_neighbour`]:
    /// on channel 7 it sweeps for avatars or casts a ray east, and says what
    /// it found.
    const SENSING_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"sense\")
        {
            llSensor(\"\", NULL_KEY, AGENT, 96.0, PI);
        }
        else if (message == \"ray\")
        {
            list hits = llCastRay(llGetPos() + <0.6, 0.0, 0.0>, llGetPos() + <10.0, 0.0, 0.0>,
                [RC_DATA_FLAGS, RC_GET_NORMAL]);
            vector at = llList2Vector(hits, 1);
            llShout(0, \"ray \" + (string)llGetListLength(hits) + \" \"
                + (string)llList2Integer(hits, -1) + \" \"
                + (string)llRound(at.x * 100.0) + \" \"
                + (string)llList2Vector(hits, 2));
        }
    }

    sensor(integer n)
    {
        llShout(0, \"sensed \" + (string)n + \" \" + llDetectedName(0) + \" \"
            + (string)llDetectedType(0));
    }

    no_sensor()
    {
        llShout(0, \"sensed none\");
    }
}
";

    /// A scripted prim's sweep finds the avatar standing near, typed as its
    /// grid types an avatar, and its ray east meets the face of the box 2 m
    /// away — on a grid imitating `imitated`.
    async fn a_prim_senses_the_avatar_and_casts_at_its_neighbour(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[
            ScriptedBox {
                local_id: sl_proto::RegionLocalObjectId(0xA00),
                source: SENSING_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: sl_proto::RegionLocalObjectId(0xA01),
                source: "default { state_entry() { } }".to_owned(),
                experience: None,
            },
        ])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        scene.shout("sense").await?;
        scene.tick(3).await?;
        let kind = if imitated == ImitatedGrid::SecondLife {
            3
        } else {
            1
        };
        assert_eq!(
            shouted(&mut scene).await,
            vec![format!("sensed 1 Test User {kind}")]
        );
        scene.shout("ray").await?;
        scene.tick(2).await?;
        // The neighbour's near face is at 133.5; the normal points back west.
        assert_eq!(
            shouted(&mut scene).await,
            vec!["ray 4 1 13350 <-1.00000, 0.00000, 0.00000>".to_owned()]
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_prim_senses_the_avatar_and_casts_at_its_neighbour_on_second_life()
    -> Result<(), TestError> {
        a_prim_senses_the_avatar_and_casts_at_its_neighbour(ImitatedGrid::SecondLife).await
    }

    /// The land box of [`a_prim_reads_its_land_and_region`]: on channel 7 it
    /// says what it reads of the parcel, the region and the ground, sets the
    /// parcel's music and reads it back.
    const LAND_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        list parcel = llGetParcelDetails(llGetPos(), [PARCEL_DETAILS_NAME, PARCEL_DETAILS_AREA]);
        llShout(0, llGetRegionName() + \"|\" + llList2CSV(parcel) + \"|\"
            + (string)llRound(llGround(ZERO_VECTOR)) + \"|\" + llGetEnv(\"sim_channel\") + \"|\"
            + (string)llEdgeOfWorld(llGetPos(), <1.0, 0.0, 0.0>) + \"|\"
            + (string)llGetRegionCorner() + \"|\" + (string)llGetRegionAgentCount());
        llSetParcelMusicURL(\"http://example.com/stream\");
        llShout(0, \"music \" + llGetParcelMusicURL());
    }
}
";

    /// A scripted prim reads its parcel, its region and the ground as the
    /// fake grid keeps them, and sets the parcel's music — on a grid imitating
    /// `imitated`.
    async fn a_prim_reads_its_land_and_region(imitated: ImitatedGrid) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xA00),
            source: LAND_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut fixture = fixture;
        fixture.world.add_parcel(
            sl_fake_grid::world::region_wide_parcel(
                sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID,
                sl_types::key::OwnerKey::Agent(box_owner()),
                sl_fake_grid::scenario::STOCK_PARCEL_NAME,
            ),
            sl_fake_grid::scenario::stock_parcel_id(),
            0.0,
        );
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        scene.shout("land").await?;
        // llSetParcelMusicURL holds the script 2 s on both grids.
        scene.tick(150).await?;
        let channel = if imitated == ImitatedGrid::SecondLife {
            "Second Life Server"
        } else {
            "OpenSim"
        };
        let mut lines = Vec::new();
        let mut music = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            match seen {
                Seen::Chat(ChatType::Shout, message) => lines.push(message),
                Seen::Music(url) => music.push(url),
                _other => {}
            }
        }
        assert_eq!(
            lines,
            vec![
                format!(
                    "Fake Region|Fake Grid Parcel, 65536|25|{channel}|1|{}|1",
                    said_vector(imitated, 256_000.0, 256_000.0, 0.0)
                ),
                "music http://example.com/stream".to_owned(),
            ]
        );
        assert_eq!(
            music.last(),
            Some(&Some("http://example.com/stream".to_owned())),
            "the avatar on the parcel is sent its new music"
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_prim_reads_its_land_and_region_on_second_life() -> Result<(), TestError> {
        a_prim_reads_its_land_and_region(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_prim_reads_its_land_and_region_on_opensim() -> Result<(), TestError> {
        a_prim_reads_its_land_and_region(ImitatedGrid::OpenSim).await
    }

    /// The URL box of [`a_script_serves_its_url_and_sends_requests`]: it asks
    /// for a URL and shouts it, answers every request with what it read of it,
    /// and on channel 7 sends a request to its own URL or off the grid,
    /// shouting what comes back.
    const URL_SOURCE: &str = "string url;
default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
        llRequestURL();
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"own\")
        {
            llHTTPRequest(url + \"/own\", [HTTP_METHOD, \"POST\"], \"self\");
        }
        else if (message == \"off\")
        {
            llHTTPRequest(\"http://example.invalid/\", [], \"\");
        }
    }

    http_request(key id, string method, string body)
    {
        if (method == URL_REQUEST_GRANTED)
        {
            url = body;
            llShout(0, \"url\");
            return;
        }
        llShout(0, \"inbound \" + method + \" \" + llGetHTTPHeader(id, \"x-path-info\") + \" \" + body
            + \" \" + llGetHTTPHeader(id, \"x-secondlife-shard\")
            + \" \" + (string)(llGetHTTPHeader(id, \"x-secondlife-object-key\") == (string)llGetKey()));
        llHTTPResponse(id, 201, \"pong \" + body);
    }

    http_response(key id, integer status, list metadata, string body)
    {
        llShout(0, \"response \" + (string)status + \" \" + llGetSubString(body, 0, 30));
    }
}
";

    /// A scripted prim is granted a URL on the fake grid's HTTP service; a
    /// request from outside reaches its script and comes back with what it
    /// answers; its request to its own URL arrives with the grid's headers;
    /// and one off the grid fails cleanly with no responder — on a grid
    /// imitating `imitated`.
    async fn a_script_serves_its_url_and_sends_requests(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xA00),
            source: URL_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(3).await?;
        assert_eq!(shouted(&mut scene).await, vec!["url".to_owned()]);
        let url = scene
            .grid
            .script_urls()
            .into_iter()
            .next()
            .ok_or("no URL granted")?;
        let opensim = imitated == ImitatedGrid::OpenSim;
        assert!(
            url.contains(if opensim { "/lslhttp/" } else { "/cap/" }),
            "{url}"
        );
        // From outside: the request waits on the script's answer while the
        // region ticks.
        let client = reqwest::Client::builder().no_proxy().build()?;
        let fetch = tokio::spawn(client.post(format!("{url}/ext")).body("ping").send());
        for _ in 0..20 {
            scene.tick(1).await?;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answer = fetch.await??;
        assert_eq!(answer.status().as_u16(), 201);
        assert_eq!(answer.text().await?, "pong ping");
        let ext_path = if opensim { "//ext" } else { "/ext" };
        let shard = if opensim { "OpenSim" } else { "Production" };
        assert_eq!(
            shouted(&mut scene).await,
            vec![format!("inbound POST {ext_path} ping  0")]
        );
        // Its own URL, from the script: the grid's headers arrive with it.
        scene.shout("own").await?;
        scene.tick(6).await?;
        let own_path = if opensim { "//own" } else { "/own" };
        assert_eq!(
            shouted(&mut scene).await,
            vec![
                format!("inbound POST {own_path} self {shard} 1"),
                "response 201 pong self".to_owned(),
            ]
        );
        // Off the grid: no responder, a clean failure.
        scene.shout("off").await?;
        scene.tick(4).await?;
        assert_eq!(
            shouted(&mut scene).await,
            vec!["response 499 The fake grid sends no request ".to_owned()]
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_serves_its_url_and_sends_requests_on_second_life() -> Result<(), TestError> {
        a_script_serves_its_url_and_sends_requests(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_serves_its_url_and_sends_requests_on_opensim() -> Result<(), TestError> {
        a_script_serves_its_url_and_sends_requests(ImitatedGrid::OpenSim).await
    }

    /// The pose box of [`a_script_animates_and_takes_the_controls_of_an_avatar`]:
    /// on channel 7 it asks the avatar speaking to let it animate and take
    /// controls, then dances it, takes the forward key and says what it reads
    /// of it; asked again it says whether the dance plays, and it says
    /// every change of the keys.
    const AVATAR_SOURCE: &str = "key agent;
default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"ask\")
        {
            agent = id;
            llRequestPermissions(id, PERMISSION_TRIGGER_ANIMATION | PERMISSION_TAKE_CONTROLS);
        }
        else if (message == \"list\")
        {
            llShout(0, \"dancing \" + (string)(llListFindList(llGetAnimationList(agent),
                [(key)\"b68a3d7c-de9e-fc87-eec8-543d787e5b0d\"]) != -1));
        }
        else if (message == \"held\")
        {
            llShout(0, \"held \" + (string)llGetPermissions());
        }
    }

    run_time_permissions(integer perms)
    {
        llStartAnimation(\"dance1\");
        llTakeControls(CONTROL_FWD, TRUE, FALSE);
        llShout(0, \"granted \" + (string)perms + \" \" + llGetAnimation(agent) + \" \"
            + llKey2Name(agent) + \" \" + llGetUsername(agent));
    }

    control(key id, integer level, integer edge)
    {
        if (edge)
        {
            llShout(0, \"control \" + (string)level + \" \" + (string)edge);
        }
    }
}
";

    /// A scripted prim is granted animation and controls by the avatar, plays
    /// a dance on it that its animation list then holds, reads its state and
    /// names, and hears the forward key the viewer
    /// holds and lets go — on a grid imitating `imitated`.
    async fn a_script_animates_and_takes_the_controls_of_an_avatar(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xA00),
            source: AVATAR_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        let question = scene.ask("ask").await?;
        scene
            .answer(&question, sl_types::lsl::ScriptPermissions(0x14))
            .await?;
        scene.tick(3).await?;
        assert_eq!(
            shouted(&mut scene).await,
            vec!["granted 20 Standing Test User test.user".to_owned()]
        );
        scene.shout("list").await?;
        scene.tick(2).await?;
        assert_eq!(shouted(&mut scene).await, vec!["dancing 1".to_owned()]);
        scene
            .commands
            .send(Command::SetControls(sl_proto::ControlFlags::AT_POS))
            .await?;
        for _ in 0..6 {
            scene.tick(1).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        scene
            .commands
            .send(Command::SetControls(sl_proto::ControlFlags::empty()))
            .await?;
        for _ in 0..6 {
            scene.tick(1).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            shouted(&mut scene).await,
            vec!["control 1 1".to_owned(), "control 0 1".to_owned()]
        );
        // The viewer's revoke of the animation permissions names the region,
        // for every prim in it (`money/lapse`): the controls stay.
        let region_id = scene.grid.region_id(REGION).ok_or("no region id")?;
        scene
            .send(
                Command::RevokeScriptPermissions {
                    object_id: sl_types::key::ObjectKey::from(region_id),
                    permissions: sl_types::lsl::ScriptPermissions(0x10 | 0x8000),
                },
                |event| matches!(event, ServerEvent::RevokeScriptPermissions { .. }),
            )
            .await?;
        scene.tick(1).await?;
        scene.shout("held").await?;
        scene.tick(2).await?;
        assert_eq!(shouted(&mut scene).await, vec!["held 4".to_owned()]);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_animates_and_takes_the_controls_of_an_avatar_on_second_life()
    -> Result<(), TestError> {
        a_script_animates_and_takes_the_controls_of_an_avatar(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_animates_and_takes_the_controls_of_an_avatar_on_opensim()
    -> Result<(), TestError> {
        a_script_animates_and_takes_the_controls_of_an_avatar(ImitatedGrid::OpenSim).await
    }

    /// The timing box's script: how long `llModPow` and `llTextBox` hold it,
    /// and how long thirteen `llSay` lines on channel 0 in a row take, each
    /// to a tenth of a second.
    const DELAYS_SOURCE: &str = "string tenth(float seconds)
{
    return (string)(llRound(seconds * 10.0) / 10.0);
}

default
{
    state_entry()
    {
        float before = llGetTime();
        llModPow(2, 10, 1000);
        float modpow = llGetTime() - before;
        before = llGetTime();
        llTextBox(llGetOwner(), \"timing\", -7402);
        float textbox = llGetTime() - before;
        before = llGetTime();
        integer i;
        for (i = 0; i < 13; ++i)
        {
            llSay(0, \"line \" + (string)i);
        }
        float flood = llGetTime() - before;
        llShout(0, \"delays modpow=\" + tenth(modpow) + \" textbox=\" + tenth(textbox)
            + \" flood=\" + tenth(flood));
    }
}
";

    /// A script on the fake grid is held as long as its grid holds it
    /// (`throttle/delays`, `throttle/chat`): `llModPow` a second on OpenSim and
    /// nothing on Second Life, `llTextBox` the other way round, and OpenSim's
    /// twelfth line on channel 0 within a second two seconds more.
    async fn a_script_is_held_as_its_grid_holds_it(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: COUNTER,
            source: DELAYS_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, region).await?;
        // A tenth of a second a tick: the four seconds OpenSim takes, and
        // the start.
        scene.tick(60).await?;
        let expected = if imitated == ImitatedGrid::OpenSim {
            "delays modpow=1.000000 textbox=1.000000 flood=2.000000"
        } else {
            "delays modpow=0.000000 textbox=0.000000 flood=0.000000"
        };
        assert_eq!(scene.line("delays ").await?, expected);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_is_held_as_second_life_holds_it() -> Result<(), TestError> {
        a_script_is_held_as_its_grid_holds_it(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_is_held_as_opensim_holds_it() -> Result<(), TestError> {
        a_script_is_held_as_its_grid_holds_it(ImitatedGrid::OpenSim).await
    }

    /// A script that teleports its owner when told to: `ask` asks for
    /// `PERMISSION_TELEPORT`, `tp x y` sends the owner to `<x, y, 30>` in the
    /// region, `global x y` the same by global coordinates, and `where` says
    /// where the owner stands, to the metre.
    const TELEPORT_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        list words = llParseString2List(message, [\" \"], []);
        string verb = llList2String(words, 0);
        vector aim = <llList2Float(words, 1), llList2Float(words, 2), 30.0>;
        if (verb == \"ask\")
        {
            llRequestPermissions(llGetOwner(), PERMISSION_TELEPORT);
        }
        else if (verb == \"tp\")
        {
            llTeleportAgent(llGetOwner(), \"\", aim, aim + <1.0, 0.0, 0.0>);
        }
        else if (verb == \"global\")
        {
            llTeleportAgentGlobalCoords(llGetOwner(), llGetRegionCorner(), aim,
                aim + <1.0, 0.0, 0.0>);
        }
        else if (verb == \"where\")
        {
            vector at = llList2Vector(llGetObjectDetails(llGetOwner(), [OBJECT_POS]), 0);
            llShout(0, \"where \" + (string)llRound(at.x) + \" \" + (string)llRound(at.y));
        }
    }
}
";

    /// What a scripted teleport showed the client: the start's flags, the
    /// local teleport's flags and landing, and the alerts that came with it.
    async fn teleported(
        scene: &mut Scene,
    ) -> Result<(u32, u32, sl_types::map::RegionCoordinates, Vec<String>), TestError> {
        let started = scene
            .next("the scripted teleport's start", |seen| match seen {
                Seen::TeleportStarted(flags) => Some(flags),
                _other => None,
            })
            .await?;
        let (flags, landed) = scene
            .next("the scripted teleport's landing", |seen| match seen {
                Seen::TeleportLocal(flags, landed) => Some((flags, landed)),
                _other => None,
            })
            .await?;
        let mut alerts = Vec::new();
        while let Ok(Some(seen)) = tokio::time::timeout(QUIET, scene.seen.recv()).await {
            if let Seen::Alert(alert) = seen {
                alerts.push(alert);
            }
        }
        Ok((started, flags, landed, alerts))
    }

    /// Whether `landed` is `<x, y>` across the ground, to within a centimetre.
    fn lands_at(landed: sl_types::map::RegionCoordinates, x: f32, y: f32) -> bool {
        (landed.x() - x).abs() < 0.01 && (landed.y() - y).abs() < 0.01
    }

    /// A script granted `PERMISSION_TELEPORT` teleports its owner within the
    /// region, by `llTeleportAgent` and by `llTeleportAgentGlobalCoords`: an
    /// ordinary local teleport with each grid's flags, the avatar standing at
    /// the aim for the script to read, and on Second Life an alert naming the
    /// object for the first teleport after the grant alone
    /// (`experience/powers`) — on a grid imitating `imitated`.
    async fn a_script_teleports_its_owner(imitated: ImitatedGrid) -> Result<(), TestError> {
        let mut scene = seat_scene(imitated, TELEPORT_SOURCE).await?;
        let second_life = imitated == ImitatedGrid::SecondLife;
        let question = scene.ask("ask").await?;
        scene
            .answer(
                &question,
                sl_types::lsl::ScriptPermissions(sl_types::lsl::ScriptPermissions::TELEPORT),
            )
            .await?;
        scene.tick(2).await?;

        scene.say_seven("tp 120 140").await?;
        scene.tick(2).await?;
        let (started, flags, landed, alerts) = teleported(&mut scene).await?;
        let local = if second_life { 0x2_0010 } else { 0x10 };
        assert_eq!((started, flags), (local, local));
        assert!(lands_at(landed, 120.0, 140.0), "{landed:?}");
        let alerted = if second_life {
            vec![
                "You have been teleported by the object 'Object' on the parcel '' owned by \
                 Test User."
                    .to_owned(),
            ]
        } else {
            Vec::new()
        };
        assert_eq!(alerts, alerted);
        scene.say_seven("where").await?;
        scene.tick(2).await?;
        assert_eq!(scene.line("where ").await?, "where 120 140");

        // The teleport back is not alerted again.
        scene.say_seven("tp 125 130").await?;
        scene.tick(2).await?;
        let (_started, _flags, landed, alerts) = teleported(&mut scene).await?;
        assert!(lands_at(landed, 125.0, 130.0), "{landed:?}");
        assert_eq!(alerts, Vec::<String>::new());

        scene.say_seven("global 110 150").await?;
        scene.tick(2).await?;
        let (started, flags, landed, _alerts) = teleported(&mut scene).await?;
        let global = if second_life { 0x3_0000 } else { 0x10 };
        assert_eq!((started, flags), (global, global));
        assert!(lands_at(landed, 110.0, 150.0), "{landed:?}");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_script_teleports_its_owner_on_second_life() -> Result<(), TestError> {
        a_script_teleports_its_owner(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_script_teleports_its_owner_on_opensim() -> Result<(), TestError> {
        a_script_teleports_its_owner(ImitatedGrid::OpenSim).await
    }

    /// A scripted teleport into land with a landing point, owned by somebody
    /// else: Second Life lands the avatar on the landing point when that brings
    /// it closer to the aim, and refuses the teleport with `Could not teleport
    /// closer to destination` when it does not; OpenSim, which allows direct
    /// teleport, lands it at the aim.
    async fn a_scripted_teleport_routes_to_the_landing_point(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let mut fixture = region_of(&[ScriptedBox {
            local_id: SEAT,
            source: TELEPORT_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut parcel = sl_fake_grid::world::region_wide_parcel(
            sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID,
            sl_types::key::OwnerKey::Agent(sl_types::key::AgentKey::from(uuid::Uuid::from_u128(
                0xBEEF,
            ))),
            "Routed",
        );
        parcel.landing_type = sl_proto::LandingType::LandingPoint;
        parcel.user_location = sl_types::map::RegionCoordinates::new(100.0, 100.0, 30.0);
        fixture
            .world
            .add_parcel(parcel, sl_fake_grid::scenario::stock_parcel_id(), 0.0);
        let mut scene = scene_with(
            imitated,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        let question = scene.ask("ask").await?;
        scene
            .answer(
                &question,
                sl_types::lsl::ScriptPermissions(sl_types::lsl::ScriptPermissions::TELEPORT),
            )
            .await?;
        scene.tick(2).await?;

        // Far from the landing point and near the avatar: no closer.
        let standing = scene
            .agent
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        let (near_x, near_y) = (standing.x() + 5.0, standing.y() + 5.0);
        scene.say_seven(&format!("tp {near_x} {near_y}")).await?;
        scene.tick(2).await?;
        if imitated == ImitatedGrid::SecondLife {
            let reason = scene
                .next("the refused teleport", |seen| match seen {
                    Seen::TeleportFailed(reason) => Some(reason),
                    _other => None,
                })
                .await?;
            assert_eq!(reason, "Could not teleport closer to destination");
        } else {
            let (_started, _flags, landed, _alerts) = teleported(&mut scene).await?;
            assert!(lands_at(landed, near_x, near_y), "{landed:?}");
        }

        // Beside the landing point: routed onto it.
        scene.say_seven("tp 96 96").await?;
        scene.tick(2).await?;
        let (_started, _flags, landed, _alerts) = teleported(&mut scene).await?;
        if imitated == ImitatedGrid::SecondLife {
            assert!(lands_at(landed, 100.0, 100.0), "{landed:?}");
        } else {
            assert!(lands_at(landed, 96.0, 96.0), "{landed:?}");
        }
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_scripted_teleport_routes_to_the_landing_point_on_second_life()
    -> Result<(), TestError> {
        a_scripted_teleport_routes_to_the_landing_point(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_scripted_teleport_lands_at_the_aim_on_opensim() -> Result<(), TestError> {
        a_scripted_teleport_routes_to_the_landing_point(ImitatedGrid::OpenSim).await
    }

    /// The struck box of [`a_falling_box_collides`]: counts the collision
    /// events it runs and, on channel 7, turns on `llVolumeDetect` or says
    /// what it counted and what the first thing to strike it was.
    const STRUCK_SOURCE: &str = "integer starts;
integer ends;
integer collisions;
integer type;

default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"detect\")
        {
            llVolumeDetect(TRUE);
        }
        else if (message == \"report\")
        {
            llShout(0, \"struck \" + (string)starts + \" \" + (string)ends + \" \"
                + (string)collisions + \" \" + (string)type);
        }
    }

    collision_start(integer n)
    {
        if (starts == 0)
        {
            type = llDetectedType(0);
        }
        ++starts;
    }

    collision(integer n)
    {
        ++collisions;
    }

    collision_end(integer n)
    {
        ++ends;
    }
}
";

    /// The falling box of [`a_falling_box_collides`]: on channel 7 it turns
    /// physical or back, or says what it counted of its own collisions, its
    /// landings and its movement.
    const FALLING_SOURCE: &str = "integer starts;
integer ends;
integer collisions;
integer lands;
integer lifts;
integer moves;
integer stops;

default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"drop\")
        {
            llSetStatus(STATUS_PHYSICS, TRUE);
        }
        else if (message == \"stop\")
        {
            llSetStatus(STATUS_PHYSICS, FALSE);
        }
        else if (message == \"report\")
        {
            llShout(0, \"falling \" + (string)starts + \" \" + (string)ends + \" \"
                + (string)collisions + \" \" + (string)lands + \" \" + (string)lifts
                + \" \" + (string)moves + \" \" + (string)stops);
        }
    }

    collision_start(integer n)
    {
        ++starts;
    }

    collision(integer n)
    {
        ++collisions;
    }

    collision_end(integer n)
    {
        ++ends;
    }

    land_collision_start(vector at)
    {
        ++lands;
    }

    land_collision_end(vector at)
    {
        ++lifts;
    }

    moving_start()
    {
        ++moves;
    }

    moving_end()
    {
        ++stops;
    }
}
";

    /// The struck box's region-local id in [`a_falling_box_collides`].
    const STRUCK: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0xC00);

    /// The falling box's region-local id in [`a_falling_box_collides`].
    const FALLING: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0xC01);

    /// A region holding the struck box and, two metres above it, the falling
    /// one, as `events/collision` sets them.
    fn collision_region() -> Result<sl_fake_grid::RegionFixture, TestError> {
        let mut fixture = region_of(&[
            ScriptedBox {
                local_id: STRUCK,
                source: STRUCK_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: FALLING,
                source: FALLING_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        let mut falling = fixture
            .world
            .objects
            .get_mut(FALLING)
            .ok_or("the falling box is not in the region")?;
        falling.motion.position = sl_types::lsl::Vector {
            x: 132.2,
            y: 128.0,
            z: 27.5,
        };
        drop(falling);
        Ok(fixture)
    }

    /// The `events/collision` probe's drop, on the fake grid: a box turned
    /// physical two metres above a scripted one falls onto it, and both hear
    /// the collision as their grid raises it — once on Second Life, whose
    /// box at rest sleeps and stops touching; twice on OpenSim, whose box
    /// bounces once and keeps touching until it is no longer physical, which
    /// only the struck box hears end. Under `llVolumeDetect` the box falls
    /// through, the struck one hearing a start and an end and no
    /// `collision`, the falling one nothing of it and the ground instead.
    /// The faller hears `moving_start` and `moving_end` on Second Life;
    /// OpenSim raises those for keyframed motion alone — on a grid imitating
    /// `imitated`.
    async fn a_falling_box_collides(imitated: ImitatedGrid) -> Result<(), TestError> {
        let second_life = imitated == ImitatedGrid::SecondLife;
        for detect in [false, true] {
            let first = drop_onto(imitated, detect).await?;
            // Two runs of one region raise exactly the same events.
            assert_eq!(drop_onto(imitated, detect).await?, first);
            // How many `collision` events ran is the tick rate's; whether any
            // ran is the grid's.
            let heard: Vec<String> = first
                .iter()
                .map(|line| {
                    line.split(' ')
                        .enumerate()
                        .map(|(at, field)| match (at, field) {
                            (3, "0") => "0",
                            (3, _some) => "1",
                            (_at, field) => field,
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            let expected = match (second_life, detect) {
                (true, false) => ["falling 1 1 1 0 0 1 1", "struck 1 1 1 10"],
                (false, false) => ["falling 2 1 1 0 0 0 0", "struck 2 2 1 10"],
                (true, true) => ["falling 0 0 0 1 1 1 1", "struck 1 1 0 10"],
                (false, true) => ["falling 0 0 0 1 0 0 0", "struck 1 1 0 10"],
            };
            assert_eq!(heard, expected, "volume detect {detect}");
        }
        Ok(())
    }

    /// The two boxes' reports of a drop, under `llVolumeDetect` for `detect`,
    /// in order of their text.
    async fn drop_onto(imitated: ImitatedGrid, detect: bool) -> Result<Vec<String>, TestError> {
        let fixture = collision_region()?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        if detect {
            scene.shout("detect").await?;
            scene.tick(2).await?;
        }
        scene.shout("drop").await?;
        scene.tick(40).await?;
        scene.shout("stop").await?;
        scene.tick(2).await?;
        scene.shout("report").await?;
        scene.tick(3).await?;
        let mut heard = shouted(&mut scene).await;
        heard.sort();
        scene.stop();
        Ok(heard)
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_falling_box_collides_on_second_life() -> Result<(), TestError> {
        a_falling_box_collides(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_falling_box_collides_on_opensim() -> Result<(), TestError> {
        a_falling_box_collides(ImitatedGrid::OpenSim).await
    }

    /// The box of [`an_avatar_passes_through_a_volume_detect_prim`]: on
    /// channel 7 it goes to whoever spoke, or back, and says who it detected.
    const DETECTOR_SOURCE: &str = "vector home;

default
{
    state_entry()
    {
        home = llGetPos();
        llVolumeDetect(TRUE);
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"come\")
        {
            llSetRegionPos(llList2Vector(llGetObjectDetails(id, [OBJECT_POS]), 0));
        }
        else if (message == \"go\")
        {
            llSetRegionPos(home);
        }
    }

    collision_start(integer n)
    {
        llShout(0, \"start \" + llDetectedName(0) + \" \" + (string)llDetectedType(0));
    }

    collision(integer n)
    {
        llShout(0, \"collision\");
    }

    collision_end(integer n)
    {
        llShout(0, \"end \" + llDetectedName(0));
    }
}
";

    /// A volume-detecting prim moved onto the avatar hears it come in, as its
    /// grid types an avatar, and hears it leave when moved away, with no
    /// `collision` between; the avatar is not moved — on a grid imitating
    /// `imitated`.
    async fn an_avatar_passes_through_a_volume_detect_prim(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xC10),
            source: DETECTOR_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        let before = scene
            .agent
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        scene.shout("come").await?;
        scene.tick(5).await?;
        scene.shout("go").await?;
        scene.tick(5).await?;
        let kind = if imitated == ImitatedGrid::SecondLife {
            3
        } else {
            1
        };
        assert_eq!(
            shouted(&mut scene).await,
            vec![
                format!("start Test User {kind}"),
                "end Test User".to_owned()
            ]
        );
        let after = scene
            .agent
            .with_sim(|sim| sim.arrival_position().position)
            .await;
        assert_eq!(after, before);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn an_avatar_passes_through_a_volume_detect_prim_on_second_life() -> Result<(), TestError>
    {
        an_avatar_passes_through_a_volume_detect_prim(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn an_avatar_passes_through_a_volume_detect_prim_on_opensim() -> Result<(), TestError> {
        an_avatar_passes_through_a_volume_detect_prim(ImitatedGrid::OpenSim).await
    }

    /// The platform of [`a_standing_avatar_keeps_colliding_at_its_grids_pace`]
    /// and [`avatars_stepping_on_together_are_one_collision_start`]: on
    /// channel 7 it becomes a platform 1.5 m square and slides under the
    /// feet of whoever spoke, its top 0.15 m above them, as
    /// `events/collision-standing` does, or goes back; it says what it heard.
    const PLATFORM_SOURCE: &str = "vector home;
integer collisions;
integer detected;

default
{
    state_entry()
    {
        home = llGetPos();
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"come\")
        {
            vector at = llList2Vector(llGetObjectDetails(id, [OBJECT_POS]), 0);
            vector size = llGetAgentSize(id);
            llSetPrimitiveParams([PRIM_SIZE, <1.5, 1.5, 0.2>]);
            llSetRegionPos(<at.x, at.y, at.z - size.z / 2.0 + 0.05>);
        }
        else if (message == \"go\")
        {
            llSetRegionPos(home);
        }
        else if (message == \"report\")
        {
            llShout(0, \"collisions \" + (string)collisions + \" detected \" + (string)detected);
        }
    }

    collision_start(integer n)
    {
        llShout(0, \"start \" + (string)n);
    }

    collision(integer n)
    {
        ++collisions;
        detected += n;
    }

    collision_end(integer n)
    {
        llShout(0, \"end \" + (string)n);
    }
}
";

    /// An avatar standing on a prim keeps raising `collision` in its scripts
    /// for as long as it stands there, at its grid's pace rather than every
    /// tick: at the 20 ms ticks of ubODE's step, every seventh on Second Life
    /// (7.4 a second measured, a 133 ms interval) and every third on OpenSim
    /// (a 50 ms subscription, reported on the next step past it), over the
    /// two seconds the platform is under it, from the tick it first stands
    /// on it — on a grid imitating `imitated`.
    async fn a_standing_avatar_keeps_colliding_at_its_grids_pace(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xC12),
            source: PLATFORM_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_stepped(imitated, fixture, Duration::from_millis(20)).await?;
        scene.tick(2).await?;
        scene.shout("come").await?;
        scene.tick(100).await?;
        scene.shout("go").await?;
        scene.tick(5).await?;
        scene.shout("report").await?;
        scene.tick(20).await?;
        let collisions = if imitated == ImitatedGrid::SecondLife {
            12
        } else {
            29
        };
        assert_eq!(
            shouted(&mut scene).await,
            vec![
                "start 1".to_owned(),
                "end 1".to_owned(),
                format!("collisions {collisions} detected {collisions}"),
            ]
        );
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_standing_avatar_keeps_colliding_at_its_grids_pace_on_second_life()
    -> Result<(), TestError> {
        a_standing_avatar_keeps_colliding_at_its_grids_pace(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_standing_avatar_keeps_colliding_at_its_grids_pace_on_opensim()
    -> Result<(), TestError> {
        a_standing_avatar_keeps_colliding_at_its_grids_pace(ImitatedGrid::OpenSim).await
    }

    /// Two avatars a platform slides under at once are one `collision_start`
    /// detecting both, every `collision` detects both, and one
    /// `collision_end` detects both when it leaves them, as both grids raise
    /// them (`events/collision-standing` before it filtered the other avatar
    /// out: Second Life and OpenSim under both engines started with one event
    /// of two detected) — on a grid imitating `imitated`. A scripted visitor
    /// logs in where the client does.
    async fn avatars_stepping_on_together_are_one_collision_start(
        imitated: ImitatedGrid,
    ) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xC13),
            source: PLATFORM_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_with(
            imitated,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                scripted_avatars: vec![sl_fake_grid::ScriptedAvatar::new("Scripted", "Visitor")],
                ..RegionConfig::default()
            },
            AccountConfig::new("Test", "User", "password"),
        )
        .await?;
        let visitor = scene
            .grid
            .scripted_avatars()
            .first()
            .ok_or("the grid logged in no visitor")?
            .clone();
        let arrived = tokio::time::timeout(WAIT, visitor.arrived()).await?;
        assert_ne!(arrived, sl_fake_grid::Progress::LoggingIn);
        scene.tick(2).await?;
        scene.shout("come").await?;
        scene.tick(10).await?;
        scene.shout("go").await?;
        scene.tick(5).await?;
        scene.shout("report").await?;
        scene.tick(2).await?;
        let heard = shouted(&mut scene).await;
        assert_eq!(
            heard.get(..2),
            Some(&["start 2".to_owned(), "end 2".to_owned()][..])
        );
        let report = heard.get(2).ok_or("the platform did not report")?;
        let counts: Vec<u32> = report
            .split(' ')
            .filter_map(|word| word.parse().ok())
            .collect();
        let [collisions, detected] = counts.as_slice() else {
            return Err(format!("an unexpected report: {report}").into());
        };
        assert!(*collisions > 0, "no collision between: {report}");
        assert_eq!(Some(*detected), collisions.checked_mul(2), "{report}");
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn avatars_stepping_on_together_are_one_collision_start_on_second_life()
    -> Result<(), TestError> {
        avatars_stepping_on_together_are_one_collision_start(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn avatars_stepping_on_together_are_one_collision_start_on_opensim()
    -> Result<(), TestError> {
        avatars_stepping_on_together_are_one_collision_start(ImitatedGrid::OpenSim).await
    }

    /// The mover of [`move_to_target_reaches_its_target`]: on channel 7 it
    /// turns physical and weightless and moves a metre up, saying when a
    /// target a tenth of a metre round the point is reached.
    const MOVER_SOURCE: &str = "vector home;

default
{
    state_entry()
    {
        home = llGetPos();
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        llSetBuoyancy(1.0);
        llSetStatus(STATUS_PHYSICS, TRUE);
        llTarget(home + <0.0, 0.0, 1.0>, 0.1);
        llMoveToTarget(home + <0.0, 0.0, 1.0>, 0.3);
        llResetTime();
    }

    at_target(integer handle, vector target, vector at)
    {
        llTargetRemove(handle);
        llShout(0, \"reached \" + (string)llRound(llGetTime() * 10.0) + \" \"
            + (string)llRound((at.z - home.z) * 10.0));
    }
}
";

    /// `llMoveToTarget` with a tau of 0.3 draws a physical, weightless box a
    /// metre up to within a tenth of a metre in some seven tenths of a second,
    /// as `physics/targets` measured — on a grid imitating `imitated`.
    async fn move_to_target_reaches_its_target(imitated: ImitatedGrid) -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: sl_proto::RegionLocalObjectId(0xC20),
            source: MOVER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        scene.shout("go").await?;
        scene.tick(20).await?;
        assert_eq!(shouted(&mut scene).await, vec!["reached 7 9".to_owned()]);
        scene.stop();
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn move_to_target_reaches_its_target_on_second_life() -> Result<(), TestError> {
        move_to_target_reaches_its_target(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn move_to_target_reaches_its_target_on_opensim() -> Result<(), TestError> {
        move_to_target_reaches_its_target(ImitatedGrid::OpenSim).await
    }

    // ---- OpenSim's NPCs and avatar functions ------------------------------

    /// A box that makes an NPC and drives it from what is said on channel 7:
    /// "make", "talk", "walk", "where", "sit", "touch", "about", "gone".
    fn npc_source(seat: uuid::Uuid, touched: uuid::Uuid) -> String {
        format!(
            "key npc;
default
{{
    state_entry()
    {{
        llListen(7, \"\", NULL_KEY, \"\");
    }}

    listen(integer channel, string name, key id, string message)
    {{
        if (message == \"make\")
        {{
            npc = osNpcCreate(\"Nancy\", \"Bot\", <130.0, 130.0, 25.0>, \"\");
            llShout(0, \"made \" + (string)osIsNpc(npc) + \" \" + llKey2Name(npc));
        }}
        else if (message == \"talk\")
        {{
            osNpcSay(npc, \"hello from the npc\");
        }}
        else if (message == \"walk\")
        {{
            osNpcMoveTo(npc, <135.0, 130.0, 25.0>);
        }}
        else if (message == \"where\")
        {{
            vector at = osNpcGetPos(npc);
            llShout(0, \"at \" + (string)llRound(at.x) + \" \" + (string)llRound(at.y));
        }}
        else if (message == \"sit\")
        {{
            osNpcSit(npc, \"{seat}\", OS_NPC_SIT_NOW);
        }}
        else if (message == \"touch\")
        {{
            osNpcTouch(npc, \"{touched}\", LINK_THIS);
        }}
        else if (message == \"about\")
        {{
            osNpcSetProfileAbout(npc, \"a scripted about\");
            llShout(0, \"about \" + (string)npc);
        }}
        else if (message == \"gone\")
        {{
            osNpcRemove(npc);
            llShout(0, \"left \" + (string)llGetListLength(osGetNPCList()));
        }}
    }}
}}
"
        )
    }

    /// A box that says who touched it.
    const NPC_TOUCHED_SOURCE: &str = "default
{
    touch_start(integer count)
    {
        llShout(0, \"touched by \" + llDetectedName(0));
    }
}
";

    /// The NPC maker's region-local id.
    const NPC_MAKER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x800);

    /// The seat the NPC sits on.
    const NPC_SEAT: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x801);

    /// The box the NPC touches.
    const NPC_TOUCHED: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0x802);

    /// A region holding the NPC maker, a seat and a box that says who touched
    /// it, every OSSL function allowed, the client's account owning them.
    async fn npc_scene() -> Result<Scene, TestError> {
        let region = region_of(&[
            ScriptedBox {
                local_id: NPC_MAKER,
                source: npc_source(key_of(NPC_SEAT), key_of(NPC_TOUCHED)),
                experience: None,
            },
            ScriptedBox {
                local_id: NPC_SEAT,
                source: SEAT_SOURCE.to_owned(),
                experience: None,
            },
            ScriptedBox {
                local_id: NPC_TOUCHED,
                source: NPC_TOUCHED_SOURCE.to_owned(),
                experience: None,
            },
        ])?;
        let scene = scene_with(
            ImitatedGrid::OpenSim,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(sl_lsl_runtime::vm::ossl::Settings {
                    threat_level: sl_lsl_runtime::library::ThreatLevel::Severe,
                    ..sl_lsl_runtime::vm::ossl::Settings::default()
                }),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        Ok(scene)
    }

    /// Says `message` on channel 7 and runs the ticks it takes to be heard.
    async fn tell_npc_maker(scene: &mut Scene, message: &str) -> Result<(), TestError> {
        scene.shout(message).await?;
        scene.tick(2).await
    }

    /// An NPC a script makes is shown to the viewer as an avatar named as the
    /// script named it, says what it is told to as an avatar's chat, walks
    /// where it is sent, sits as a sit request would seat it, touches as a
    /// click would, answers a profile request with the about text the script
    /// set, and leaves the viewer's view when removed.
    #[tokio::test]
    async fn an_npc_appears_speaks_walks_sits_touches_and_leaves() -> Result<(), TestError> {
        let mut scene = npc_scene().await?;
        tell_npc_maker(&mut scene, "make").await?;
        let (npc, names) = scene
            .next("the NPC's avatar", |seen| match seen {
                Seen::AddedAvatar(local_id, names) if names.contains("Nancy") => {
                    Some((local_id, names))
                }
                _other => None,
            })
            .await?;
        assert!(names.contains("LastName STRING RW SV Bot"), "{names}");
        assert_eq!(scene.line("made ").await?, "made 1 Nancy Bot");

        tell_npc_maker(&mut scene, "talk").await?;
        assert_eq!(scene.line("hello from").await?, "hello from the npc");

        tell_npc_maker(&mut scene, "walk").await?;
        scene.tick(30).await?;
        tell_npc_maker(&mut scene, "where").await?;
        assert_eq!(scene.line("at ").await?, "at 135 130");

        tell_npc_maker(&mut scene, "sit").await?;
        let link = scene.line("link ").await?;
        assert!(link.starts_with("link 2 "), "{link}");
        assert!(
            !link.contains("00000000-0000-0000-0000-000000000000"),
            "{link}"
        );

        tell_npc_maker(&mut scene, "touch").await?;
        assert_eq!(scene.line("touched by ").await?, "touched by Nancy Bot");

        // Its profile says what the script set, the rest OpenSim's words.
        tell_npc_maker(&mut scene, "about").await?;
        let about = scene.line("about ").await?;
        let npc_key = uuid::Uuid::parse_str(about.trim_start_matches("about "))?;
        scene
            .send(
                Command::RequestAvatarProperties(sl_types::key::AgentKey::from(npc_key)),
                |event| matches!(event, ServerEvent::RequestAvatarProperties { .. }),
            )
            .await?;
        let profile = scene
            .next("the NPC's profile", |seen| match seen {
                Seen::Profile(profile) if profile.avatar_id.uuid() == npc_key => Some(profile),
                _other => None,
            })
            .await?;
        assert_eq!(profile.about_text, "a scripted about");
        assert_eq!(profile.charter_member, "Non Player Character (NPC)");
        assert_eq!(profile.fl_about_text, "NPCs have no life");

        // The NPC's kill goes out before the line the script says after it.
        tell_npc_maker(&mut scene, "gone").await?;
        let removed = scene
            .next("the NPC's removal", |seen| match seen {
                Seen::Removed(local_id) if local_id == npc => Some(local_id),
                _other => None,
            })
            .await?;
        assert_eq!(removed, npc);
        assert_eq!(scene.line("left ").await?, "left 0");
        scene.stop();
        Ok(())
    }

    /// A box whose script moves its owner on channel 7: "local" a local
    /// teleport looking north, "nowhere" a teleport to a region the grid does
    /// not have.
    const OSSL_MOVER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"local\")
        {
            osLocalTeleportAgent(llGetOwner(), <140.0, 140.0, 40.0>, ZERO_VECTOR, <0.0, 1.0, 0.0>,
                OS_LTPAG_USELOOKAT);
        }
        else if (message == \"nowhere\")
        {
            osTeleportAgent(llGetOwner(), \"Nowhere\", <128.0, 128.0, 30.0>, <1.0, 0.0, 0.0>);
        }
    }
}
";

    /// `osLocalTeleportAgent` moves its owner within the region with a
    /// `TeleportLocal` and no teleport sequence, and `osTeleportAgent` to a
    /// region the grid does not have fails naming it, as OpenSim's
    /// `RequestTeleportLocation` does.
    #[tokio::test]
    async fn ossl_teleports_move_the_owner_or_name_the_missing_region() -> Result<(), TestError> {
        let region = region_of(&[ScriptedBox {
            local_id: NPC_MAKER,
            source: OSSL_MOVER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_with(
            ImitatedGrid::OpenSim,
            region,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(sl_lsl_runtime::vm::ossl::Settings {
                    threat_level: sl_lsl_runtime::library::ThreatLevel::Severe,
                    ..sl_lsl_runtime::vm::ossl::Settings::default()
                }),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;
        tell_npc_maker(&mut scene, "local").await?;
        let (_flags, landed) = scene
            .next("the local teleport", |seen| match seen {
                Seen::TeleportLocal(flags, position) => Some((flags, position)),
                _other => None,
            })
            .await?;
        assert!(
            (landed.x() - 140.0).abs() < 0.01 && (landed.y() - 140.0).abs() < 0.01,
            "{landed:?}"
        );
        tell_npc_maker(&mut scene, "nowhere").await?;
        let reason = scene
            .next("the teleport's failure", |seen| match seen {
                Seen::TeleportFailed(reason) => Some(reason),
                _other => None,
            })
            .await?;
        assert_eq!(reason, "The region 'Nowhere' could not be found.");
        scene.stop();
        Ok(())
    }

    /// A box whose script, owned by the estate's owner, changes the region on
    /// channel 7 with OpenSim's land writers.
    const LAND_WRITER_SOURCE: &str = "default
{
    state_entry()
    {
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"ground\")
        {
            integer set = osSetTerrainHeight(130, 130, 40.0);
            llOwnerSay(\"ground \" + (string)set + \" \" + (string)osGetTerrainHeight(130, 130));
        }
        else if (message == \"water\")
        {
            osSetRegionWaterHeight(15.5);
        }
        else if (message == \"notice\")
        {
            osRegionNotice(\"hi\");
        }
        else if (message == \"share\")
        {
            integer set = lsSetWindlightScene([WL_WATER_COLOR, <8.0, 16.0, 32.0>]);
            llOwnerSay(\"share \" + (string)set + \" \"
                + llList2CSV(lsGetWindlightScene([WL_WATER_COLOR])));
        }
        else if (message == \"cut\")
        {
            osParcelSubdivide(<0.0, 0.0, 0.0>, <64.0, 64.0, 0.0>);
            llOwnerSay(\"cut \" + llList2CSV(llGetParcelDetails(<10.0, 10.0, 0.0>,
                [PARCEL_DETAILS_AREA])) + \" \" + llList2CSV(llGetParcelDetails(
                <100.0, 100.0, 0.0>, [PARCEL_DETAILS_AREA])));
        }
        else if (message == \"join\")
        {
            osParcelJoin(<0.0, 0.0, 0.0>, <256.0, 256.0, 0.0>);
            llOwnerSay(\"join \" + llList2CSV(llGetParcelDetails(<10.0, 10.0, 0.0>,
                [PARCEL_DETAILS_AREA])));
        }
    }
}
";

    /// OpenSim's land writers change the region its viewers are in: a moved
    /// height goes out as its patch after the tick, the water line in the
    /// region's record, a notice as an alert, a LightShare scene reads back
    /// as it was set, and a parcel cut off and joined back is the size it
    /// should be — under the stock `[OSSL]` settings, the script's owner the
    /// estate's.
    #[tokio::test]
    async fn ossl_land_writers_move_the_ground_the_water_the_sky_and_the_parcels()
    -> Result<(), TestError> {
        let mut fixture = region_of(&[ScriptedBox {
            local_id: NPC_MAKER,
            source: LAND_WRITER_SOURCE.to_owned(),
            experience: None,
        }])?;
        fixture.world.add_parcel(
            sl_fake_grid::world::region_wide_parcel(
                sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID,
                sl_types::key::OwnerKey::Agent(box_owner()),
                "Estate",
            ),
            sl_fake_grid::scenario::stock_parcel_id(),
            0.0,
        );
        let mut scene = scene_with(
            ImitatedGrid::OpenSim,
            fixture,
            RegionConfig {
                heartbeat: HeartbeatConfig::stepped(Duration::from_millis(100)),
                ossl: Some(sl_lsl_runtime::vm::ossl::Settings::stock()),
                ..RegionConfig::default()
            },
            AccountConfig {
                agent_id: Some(box_owner()),
                estate_manager: true,
                ..AccountConfig::new("Test", "User", "password")
            },
        )
        .await?;
        scene.tick(2).await?;

        tell_npc_maker(&mut scene, "ground").await?;
        assert_eq!(scene.line("ground ").await?, "ground 1 40.000000");
        let moved = scene
            .next("the moved patch", |seen| match seen {
                Seen::Land(patch)
                    if (patch.patch_x, patch.patch_y) == (8, 8)
                        && patch
                            .values
                            .get(2 + 2 * 16)
                            .is_some_and(|height| (height - 40.0).abs() < 0.5) =>
                {
                    Some(patch)
                }
                _other => None,
            })
            .await?;
        assert_eq!(moved.values.len(), 256);

        tell_npc_maker(&mut scene, "water").await?;
        let water = scene
            .next("the new water line", |seen| match seen {
                Seen::Water(height) if (height - 15.5).abs() < 0.01 => Some(height),
                _other => None,
            })
            .await?;
        assert!((water - 15.5).abs() < 0.01);

        tell_npc_maker(&mut scene, "notice").await?;
        let notice = scene
            .next("the region notice", |seen| match seen {
                Seen::Alert(text) if text.starts_with("hi") => Some(text),
                _other => None,
            })
            .await?;
        assert_eq!(notice, "hi\n");

        tell_npc_maker(&mut scene, "share").await?;
        assert_eq!(
            scene.line("share ").await?,
            "share 1 0, <8.000000, 16.000000, 32.000000>"
        );

        tell_npc_maker(&mut scene, "cut").await?;
        assert_eq!(scene.line("cut ").await?, "cut 4096 61440");
        tell_npc_maker(&mut scene, "join").await?;
        assert_eq!(scene.line("join ").await?, "join 65536");
        scene.stop();
        Ok(())
    }

    /// The box of [`a_physical_prim_moves_as_it_is_told`]: on channel 7 it
    /// is kicked, pushed, played a keyframed motion or driven as a sled, and
    /// says how far it went, in centimetres, and how many `moving_start` and
    /// `moving_end` it heard.
    const PHYSICAL_MOVER_SOURCE: &str = "vector home;
integer starts;
integer ends;

default
{
    state_entry()
    {
        home = llGetPos();
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"impulse\")
        {
            llSetBuoyancy(1.0);
            llSetStatus(STATUS_PHYSICS, TRUE);
            llApplyImpulse(<0.0, 0.0, llGetMass()>, FALSE);
        }
        else if (message == \"force\")
        {
            llSetBuoyancy(1.0);
            llSetStatus(STATUS_PHYSICS, TRUE);
            llSetForce(<llGetMass(), 0.0, 0.0>, FALSE);
        }
        else if (message == \"keyframed\")
        {
            llSetPrimitiveParams([PRIM_PHYSICS_SHAPE_TYPE, PRIM_PHYSICS_SHAPE_CONVEX]);
            llSetKeyframedMotion([<0.0, 0.0, 0.5>, ZERO_ROTATION, 1.0], []);
        }
        else if (message == \"sled\")
        {
            llSetVehicleType(VEHICLE_TYPE_SLED);
            llSetVehicleVectorParam(VEHICLE_LINEAR_MOTOR_DIRECTION, <1.0, 0.0, 0.0>);
            llSetVehicleFloatParam(VEHICLE_LINEAR_MOTOR_TIMESCALE, 0.2);
            llSetStatus(STATUS_PHYSICS, TRUE);
        }
        else if (message == \"report\")
        {
            vector moved = llGetPos() - home;
            llShout(0, \"moved \" + (string)llRound(moved.x * 100.0) + \" \"
                + (string)llRound(moved.y * 100.0) + \" \"
                + (string)llRound(moved.z * 100.0) + \" \"
                + (string)starts + \" \" + (string)ends);
        }
    }

    moving_start()
    {
        ++starts;
    }

    moving_end()
    {
        ++ends;
    }
}
";

    /// The mover's region-local id.
    const PHYSICAL_MOVER: sl_proto::RegionLocalObjectId = sl_proto::RegionLocalObjectId(0xD00);

    /// What the mover says after `command` and `ticks` ticks of 100 ms, on a
    /// grid imitating `imitated`: east, north and up in centimetres, its
    /// `moving_start`s and its `moving_end`s.
    async fn moved_by(
        imitated: ImitatedGrid,
        command: &str,
        ticks: u32,
    ) -> Result<[i32; 5], TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: PHYSICAL_MOVER,
            source: PHYSICAL_MOVER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(imitated, fixture).await?;
        scene.tick(2).await?;
        scene.shout(command).await?;
        scene.tick(ticks).await?;
        scene.shout("report").await?;
        scene.tick(3).await?;
        let heard = shouted(&mut scene).await;
        scene.stop();
        let line = heard
            .iter()
            .find_map(|line| line.strip_prefix("moved "))
            .ok_or_else(|| format!("the mover said nothing of its move: {heard:?}"))?;
        let numbers: Vec<i32> = line
            .split(' ')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|error| format!("{line}: {error}"))?;
        numbers
            .try_into()
            .map_err(|numbers| format!("not five numbers: {numbers:?}").into())
    }

    /// A weightless physical prim kicked up by its mass in newton-seconds
    /// rises at a metre a second; one pushed east by a steady force of its
    /// mass in newtons speeds up a metre a second every second; a keyframed
    /// motion half a metre up in a second plays out, raising its
    /// `moving_start` and `moving_end` on both grids; and a sled whose motor
    /// pushes east goes east. Second Life raises `moving_start` for the
    /// physical moves too; OpenSim for keyframed motion alone — on a grid
    /// imitating `imitated`.
    async fn a_physical_prim_moves_as_it_is_told(imitated: ImitatedGrid) -> Result<(), TestError> {
        let moving = i32::from(imitated == ImitatedGrid::SecondLife);
        // A second of rising at 1 m/s, the impulse given at the next step.
        let impulse = moved_by(imitated, "impulse", 10).await?;
        let [east, north, up, starts, _ends] = impulse;
        assert_eq!((east, north, starts), (0, 0, moving), "impulse {impulse:?}");
        assert!((90..=100).contains(&up), "impulse {impulse:?}");
        // Half of 1 m/s² times a second squared, give or take a step.
        let force = moved_by(imitated, "force", 10).await?;
        let [east, north, up, starts, _ends] = force;
        assert_eq!((north, up, starts), (0, 0, moving), "force {force:?}");
        assert!((40..=60).contains(&east), "force {force:?}");
        // Done in the second, whatever Second Life's start waits for.
        let motion = moved_by(imitated, "keyframed", 20).await?;
        assert_eq!(motion, [0, 0, 50, 1, 1], "keyframed");
        let sled = moved_by(imitated, "sled", 15).await?;
        let [east, north, _up, _starts, _ends] = sled;
        assert_eq!(north, 0, "sled {sled:?}");
        assert!(east > 30, "sled {sled:?}");
        Ok(())
    }

    /// On a grid imitating Second Life.
    #[tokio::test]
    async fn a_physical_prim_moves_as_it_is_told_on_second_life() -> Result<(), TestError> {
        a_physical_prim_moves_as_it_is_told(ImitatedGrid::SecondLife).await
    }

    /// On a grid imitating OpenSim.
    #[tokio::test]
    async fn a_physical_prim_moves_as_it_is_told_on_opensim() -> Result<(), TestError> {
        a_physical_prim_moves_as_it_is_told(ImitatedGrid::OpenSim).await
    }

    /// The box of [`a_character_walks_to_its_goal`]: told to walk, it
    /// becomes a character and goes to the navmesh's point three metres
    /// east; it says each `path_update` and, told to, how far it went.
    const WALKER_SOURCE: &str = "vector home;

default
{
    state_entry()
    {
        home = llGetPos();
        llListen(7, \"\", NULL_KEY, \"\");
    }

    listen(integer channel, string name, key id, string message)
    {
        if (message == \"walk\")
        {
            llCreateCharacter([CHARACTER_DESIRED_SPEED, 2.0]);
            llNavigateTo(llList2Vector(llGetClosestNavPoint(home + <3.0, 0.0, 0.0>, []), 0), []);
        }
        else if (message == \"report\")
        {
            vector moved = llGetPos() - home;
            llShout(0, \"walked \" + (string)llRound(moved.x) + \" \"
                + (string)llList2Integer(llGetObjectDetails(llGetKey(),
                    [OBJECT_PATHFINDING_TYPE]), 0));
        }
    }

    path_update(integer type, list reserved)
    {
        llShout(0, \"path \" + (string)type);
    }
}
";

    /// A character told to go to a point three metres east turns physical,
    /// walks there at its speed, raising `path_update`
    /// `PU_SLOWDOWN_DISTANCE_REACHED` and then `PU_GOAL_REACHED`
    /// (`physics/character` on aditi), and stops; its pathfinding type is
    /// `OPT_CHARACTER`. Second Life's: OpenSim compiles none of it.
    #[tokio::test]
    async fn a_character_walks_to_its_goal() -> Result<(), TestError> {
        let fixture = region_of(&[ScriptedBox {
            local_id: PHYSICAL_MOVER,
            source: WALKER_SOURCE.to_owned(),
            experience: None,
        }])?;
        let mut scene = scene_of(ImitatedGrid::SecondLife, fixture).await?;
        scene.tick(2).await?;
        scene.shout("walk").await?;
        scene.tick(40).await?;
        scene.shout("report").await?;
        scene.tick(3).await?;
        let heard = shouted(&mut scene).await;
        scene.stop();
        assert_eq!(heard, vec!["path 0", "path 1", "walked 3 2"]);
        Ok(())
    }
}
