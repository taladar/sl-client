//! End-to-end logins on the fake grid, through the automation driver alone:
//! what a viewer has to get through between a password and a region, on both
//! backends.
//!
//! - **Both flavours.** The two answer a login differently in ways the viewer
//!   has to survive (`book/src/gridspec/login.md`): a Second-Life-flavoured
//!   grid trims the response to the `options` list, sends a benefits package
//!   and a maturity preference and no `home`; an OpenSim-flavoured one ignores
//!   the list, sends `home` and no benefits. Both name the Library's owner,
//!   which is who the viewer fetches the Library's contents as — so the test
//!   opens the Library and waits for its item.
//! - **A clicked link.** A viewer started with a SLURL logs in at the place it
//!   names; one started with a map link opens the map there after the arrival.
//! - **A second factor.** An account behind MFA is answered with a challenge
//!   first; the viewer answers it with the token and logs in.
//! - **Terms of service and a critical message.** A grid that holds the login
//!   for both shows each in its window, the terms first: their Continue is
//!   greyed until the consent box is ticked, and each Continue logs in again
//!   accepting what it was held for, until the viewer is let in.
//! - **A refusal.** A login the grid declines ends the run with the grid's own
//!   reason and text — each flavour's measured words for an avatar it believes
//!   is already logged in.
//! - **A second login from elsewhere.** Both live grids kick the session an
//!   avatar already had when its account logs in again, and differ in what they
//!   tell the newcomer: Second Life admits it, OpenSim refuses it. The viewer
//!   that was kicked stays open either way: the world goes grey behind the
//!   logged-out notice, which gives the grid's reason in its words, and the
//!   notice's Quit, or its View IM & Chat and then the menu's Quit, ends the
//!   run cleanly.
//! - **A quit.** Second Life answers a `LogoutRequest`; OpenSim usually closes
//!   the session without a word, not even an acknowledgement
//!   (`book/src/gridspec/session.md` § Logout). The viewer leaves cleanly
//!   either way: on the reply, or on the session's own logout timeout.
//! - **A distant grid.** A loopback grid answers a ping in a fraction of a
//!   millisecond; Second Life's beta grid takes about 170 ms
//!   (`book/src/gridspec/session.md` § Circuits). The login, the Library and
//!   the quit are run again with every datagram held 85 ms each way, on both
//!   flavours — each with its own retransmission rule on the other end.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{InventoryRoot, Locator, Probe, Role};
    use sl_client_tokio::{Client, LoginParams, LoginRequest, StartLocation};
    use sl_e2e::{BodyError, Grid, Stage, StageBuilder, StageError};
    use sl_fake_grid::{ImitatedGrid, RegionConfig, SecondLogin};
    use sl_proto::{LoginGates, ServerEvent};
    use sl_viewer_driver::{DriverError, Viewer};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// A stage for `name` with the one viewer `Alpha` on a grid imitating
    /// `flavour`.
    fn stage(name: &str, flavour: ImitatedGrid) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig::default())
            .configure_grid(move |grid| grid.imitates(flavour))
    }

    /// Wait until `alpha` stands in a region.
    async fn arrived(alpha: &Viewer) -> Result<(), BodyError> {
        let _arrived = alpha
            .expect_state(Probe::Agent)
            .at("/region")
            .timeout(WAIT)
            .to_be_present()
            .await?;
        Ok(())
    }

    /// Check that `alpha` stands within a metre of `x`, `y` in its region,
    /// once its avatar is there.
    pub(crate) async fn stands_at(alpha: &Viewer, x: f32, y: f32) -> Result<(), BodyError> {
        let _placed = alpha
            .expect_state(Probe::Agent)
            .at("/position")
            .timeout(WAIT)
            .to_be_present()
            .await?;
        let position = alpha.agent().await?.position;
        let [at_x, at_y, _height] = position.ok_or("Alpha's position went away")?;
        assert!(
            (at_x - x).abs() < 1.0 && (at_y - y).abs() < 1.0,
            "Alpha stands at {position:?} rather than {x}, {y}"
        );
        Ok(())
    }

    /// **A clicked link**: a viewer started with credentials and a location to
    /// open logs in there.
    #[sl_e2e::stage_test]
    fn a_login_with_a_clicked_link_starts_there() -> Result<(), TestError> {
        stage("login_slurl", ImitatedGrid::SecondLife)
            .slurl("secondlife://Fake%20Region/40/50/30")
            .run(async |stage: &Stage| stands_at(&stage.viewer("Alpha")?, 40.0, 50.0).await)?;
        Ok(())
    }

    /// **A clicked map link**: a viewer started with a link that is no place to
    /// log in at opens it after the arrival. The map was never open before.
    #[sl_e2e::stage_test]
    fn a_clicked_map_link_opens_the_map_after_the_login() -> Result<(), TestError> {
        stage("login_map_link", ImitatedGrid::SecondLife)
            .slurl("secondlife:///app/worldmap/Fake%20Region/40/50/30")
            .run(async |stage: &Stage| {
                let alpha = stage.viewer("Alpha")?;
                let _shown = alpha
                    .expect(&alpha.ui().window("worldmap"))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// Open the inventory, expand the Library and wait until it lists its
    /// item: the login named the Library, its owner and its skeleton, and the
    /// viewer fetched its contents.
    async fn library_loads(alpha: &Viewer) -> Result<(), BodyError> {
        let (_wearable_type, library_item, _asset) = sl_test_assets::builtin::DEFAULT_BODY_PARTS
            .first()
            .copied()
            .ok_or("no library body part")?;
        let inventory = alpha.ui().window("inventory");
        alpha.press("Ctrl+I").await?;
        let _shown = alpha.expect(&inventory).to_be_visible().await?;
        let _expanded = inventory
            .get(Locator::role(Role::TreeItem).named("Library"))
            .timeout(WAIT)
            .double_click()
            .await?;
        let _listed = alpha
            .expect_state(Probe::Inventory {
                root: InventoryRoot::Library,
                path: Vec::new(),
            })
            .at("/items")
            .timeout(WAIT)
            .to_include(json!([{ "name": library_item }]))
            .await?;
        Ok(())
    }

    /// **A Second-Life-flavoured login**: options honoured, no `home`.
    #[sl_e2e::stage_test]
    fn a_second_life_flavoured_login_loads_the_library() -> Result<(), TestError> {
        stage("login_second_life", ImitatedGrid::SecondLife).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            arrived(alpha).await?;
            library_loads(alpha).await
        })?;
        Ok(())
    }

    /// **An OpenSim-flavoured login**: everything sent, no benefits package.
    #[sl_e2e::stage_test]
    fn an_opensim_flavoured_login_loads_the_library() -> Result<(), TestError> {
        stage("login_opensim", ImitatedGrid::OpenSim).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            arrived(alpha).await?;
            library_loads(alpha).await
        })?;
        Ok(())
    }

    /// **A second factor**: the account is challenged, the viewer answers
    /// with the token and is let in. Second Life only — OpenSim has no MFA.
    #[sl_e2e::stage_test]
    fn a_login_behind_a_second_factor_answers_the_challenge() -> Result<(), TestError> {
        stage("login_mfa", ImitatedGrid::SecondLife)
            .mfa("Alpha", "314159")
            .run(async |stage: &Stage| arrived(&stage.viewer("Alpha")?).await)?;
        Ok(())
    }

    /// The terms the gated stages hold the login for.
    const TERMS: &str = "The terms of service changed.";

    /// The critical message the gated stage holds the login for.
    const NOTICE: &str = "A critical message.";

    /// **Terms of service and a critical message**: a grid that holds the
    /// login for both shows the terms, then the message, and lets the viewer
    /// in once both are accepted.
    #[sl_e2e::stage_test]
    fn a_login_held_for_terms_and_a_critical_message_gets_through() -> Result<(), TestError> {
        StageBuilder::new("login_tos_critical")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .held_login("Alpha")
            .region(RegionConfig::default())
            .configure_grid(|grid| {
                grid.imitates(ImitatedGrid::SecondLife).gates(LoginGates {
                    tos_message: Some(TERMS.to_owned()),
                    critical_message: Some(NOTICE.to_owned()),
                    ..LoginGates::default()
                })
            })
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                accept_the_terms(alpha, TERMS).await?;
                read_the_critical_message(alpha, NOTICE).await?;
                Ok(stage.arrive("Alpha").await?)
            })?;
        Ok(())
    }

    /// Wait for `alpha`'s terms window to show `terms`, and accept them: its
    /// Continue greyed until the consent box is ticked, then pressed, which
    /// closes the window.
    pub(crate) async fn accept_the_terms(alpha: &Viewer, terms: &str) -> Result<(), BodyError> {
        let window = alpha.ui().window("login-terms");
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _text = alpha
            .expect(&window.test_id("login-terms-text:field"))
            .timeout(WAIT)
            .to_have_text(terms)
            .await?;
        let accept = window.test_id("login-terms-continue");
        let _greyed = alpha.expect(&accept).to_be_disabled().await?;
        let agree = window.test_id("login-terms-agree:checkbox");
        let _readable = alpha.expect(&agree).timeout(WAIT).to_be_enabled().await?;
        agree.check().await?;
        let _lit = alpha.expect(&accept).timeout(WAIT).to_be_enabled().await?;
        let _pressed = accept.click().await?;
        let _closed = alpha.expect(&window).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// Wait for `alpha`'s critical-message window to show `notice`, and press
    /// its Continue, which closes the window.
    async fn read_the_critical_message(alpha: &Viewer, notice: &str) -> Result<(), BodyError> {
        let window = alpha.ui().window("login-critical");
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _text = alpha
            .expect(&window.test_id("login-critical-text:field"))
            .timeout(WAIT)
            .to_have_text(notice)
            .await?;
        let _pressed = window.test_id("login-critical-continue").click().await?;
        let _closed = alpha.expect(&window).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// A stage whose one account the grid believes is already logged in, on a
    /// grid imitating `flavour`: the run must end in that flavour's refusal,
    /// reason and text. It is the fake grid's refusal that is held, so the
    /// stage runs there under any `SL_E2E_GRID`: skipped on a live grid, its
    /// run would end in `Ok` and read as a login that was not refused.
    fn refused_as_already_logged_in(name: &str, flavour: ImitatedGrid) -> Result<(), TestError> {
        let outcome = StageBuilder::new(name)
            .on_grid(Grid::Fake)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig::default())
            .configure_grid(move |grid| grid.imitates(flavour).stale_presence())
            .run(async |_stage: &Stage| Ok(()));
        let Err(StageError::Login { reason, .. }) = outcome else {
            return Err(format!("the login was not refused: {outcome:?}").into());
        };
        let expected = format!(
            "presence ({})",
            flavour.login_refusals().already_logged_in_message
        );
        if reason != expected {
            return Err(format!("refused with {reason:?}, not {expected:?}").into());
        }
        Ok(())
    }

    /// **A refusal on Second Life's flavour** reaches the run's outcome word
    /// for word.
    #[sl_e2e::stage_test]
    fn a_second_life_flavoured_refusal_is_reported_verbatim() -> Result<(), TestError> {
        refused_as_already_logged_in("login_refused_second_life", ImitatedGrid::SecondLife)
    }

    /// **A refusal on OpenSim's flavour**, in OpenSim's words.
    #[sl_e2e::stage_test]
    fn an_opensim_flavoured_refusal_is_reported_verbatim() -> Result<(), TestError> {
        refused_as_already_logged_in("login_refused_opensim", ImitatedGrid::OpenSim)
    }

    /// Log `Alpha`'s account in a second time, from a client of the test's
    /// own, while the viewer is in world; hold the grid to its flavour's answer
    /// and the viewer to staying open on the disconnect screen: the world grey
    /// behind the logged-out notice, which gives the grid's reason.
    async fn log_in_from_elsewhere(stage: &Stage, flavour: ImitatedGrid) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        frame_until(stage, alpha, "kick-before", true).await?;
        let mut heard = stage.agent("Alpha").await?.events();
        let second = Client::connect(LoginParams {
            login_uri: stage.grid()?.login_uri(),
            request: LoginRequest::new(
                sl_e2e::FIRST_NAME,
                "Alpha",
                sl_e2e::PASSWORD,
                StartLocation::Last,
                "sl-e2e-elsewhere",
                "0.0",
            ),
        })
        .await;
        match (flavour.login_refusals().second_login, second) {
            (SecondLogin::Admitted, Ok(client)) => {
                // The newcomer must not outlive the stage: log it out again.
                // Its events and diagnostics drain on unread, so the run
                // loop never stalls on a full channel.
                let running = sl_client_tokio::LiveSession::spawn(client);
                running
                    .commands
                    .send(sl_client_tokio::Command::Logout)
                    .await?;
                running.end_within(WAIT).await?;
            }
            (SecondLogin::Refused, Err(sl_client_tokio::Error::LoginRejected { failure, .. }))
                if failure.reason == "presence" => {}
            (expected, got) => {
                return Err(format!(
                    "the second login should have been {expected:?}, and was {:?}",
                    got.map(|_client| "admitted")
                )
                .into());
            }
        }
        // The grid ended the viewer's session rather than the viewer leaving.
        let ended = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::Disconnected) => break true,
                    Ok(ServerEvent::LoggedOut) | Err(_) => break false,
                    Ok(_other) => {}
                }
            }
        })
        .await?;
        if !ended {
            return Err("the session the viewer had was not kicked".into());
        }
        let _told = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_contain(flavour.login_refusals().second_login_kick_reason)
            .await?;
        frame_until(stage, alpha, "kick-after", false).await
    }

    /// A pixel with a colour to it: its channels further apart than the
    /// greyed-out world keeps any of its pixels' (a seventh of 255 at most).
    fn colourful(pixel: [u8; 3]) -> bool {
        let [red, green, blue] = pixel;
        red.max(green)
            .max(blue)
            .saturating_sub(red.min(green).min(blue))
            > 48
    }

    /// The share of the screenshot at `path`, in percent, that is
    /// [`colourful`].
    fn colourful_percent(path: &std::path::Path) -> Result<usize, BodyError> {
        let image = image::open(path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?
            .to_rgb8();
        let total = image.pixels().len().max(1);
        let matching = image.pixels().filter(|pixel| colourful(pixel.0)).count();
        Ok(matching
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or_default())
    }

    /// Screenshot `alpha` until a fifth of the frame or more is colourful
    /// (`colour`: the world in colour), or under a hundredth of it is (the
    /// world greyed out), failing with `what`.
    async fn frame_until(
        stage: &Stage,
        alpha: &Viewer,
        what: &str,
        colour: bool,
    ) -> Result<(), BodyError> {
        let artifacts = stage.artifacts("Alpha")?.to_path_buf();
        let started = tokio::time::Instant::now();
        loop {
            let shot = alpha
                .screenshot(&artifacts.join(format!("{what}.png")), None)
                .await?;
            let share = colourful_percent(&shot.path)?;
            if (colour && share >= 20) || (!colour && share < 1) {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("{what}: {share}% of the frame is colourful").into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Quit `Alpha` with the menu's chord, once it is in world, and wait until
    /// the grid has heard the logout. The stage's teardown then holds the
    /// viewer to having exited cleanly and the grid to holding no session.
    async fn quits(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let mut heard = stage.agent("Alpha").await?.events();
        stage.expect_quit("Alpha")?;
        alpha.press("Ctrl+Q").await?;
        let logged_out = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::LoggedOut) => break true,
                    Ok(ServerEvent::Disconnected) | Err(_) => break false,
                    Ok(_other) => {}
                }
            }
        })
        .await?;
        if !logged_out {
            return Err("the viewer's session ended without a logout".into());
        }
        Ok(())
    }

    /// **A quit on Second Life's flavour**, which answers the logout.
    #[sl_e2e::stage_test]
    fn a_second_life_flavoured_quit_exits_cleanly() -> Result<(), TestError> {
        stage("quit_second_life", ImitatedGrid::SecondLife).run(quits)?;
        Ok(())
    }

    /// **A quit on OpenSim's flavour**, which closes the session without
    /// answering: the viewer leaves on the session's own logout timeout.
    #[sl_e2e::stage_test]
    fn an_opensim_flavoured_quit_exits_cleanly() -> Result<(), TestError> {
        stage("quit_opensim", ImitatedGrid::OpenSim).run(quits)?;
        Ok(())
    }

    /// How long a datagram takes each way on a distant stage: half the 170 ms
    /// round trip measured to Second Life's beta grid.
    const ONE_WAY: Duration = Duration::from_millis(85);

    /// [`stage`], with every datagram held [`ONE_WAY`] in each direction.
    fn distant_stage(name: &str, flavour: ImitatedGrid) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig::default())
            .configure_grid(move |grid| grid.imitates(flavour).link_latency(ONE_WAY))
    }

    /// Log in, load the Library and quit.
    async fn loads_then_quits(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        library_loads(alpha).await?;
        quits(stage).await
    }

    /// **A distant Second-Life-flavoured grid**: the viewer arrives, fetches
    /// and leaves over a 170 ms round trip.
    #[sl_e2e::stage_test]
    fn a_distant_second_life_flavoured_grid_is_logged_into_and_left() -> Result<(), TestError> {
        distant_stage("distant_second_life", ImitatedGrid::SecondLife).run(loads_then_quits)?;
        Ok(())
    }

    /// **A distant OpenSim-flavoured grid**: the same, against a simulator
    /// that resends what is not acknowledged within a quarter of a second
    /// and never stops.
    #[sl_e2e::stage_test]
    fn a_distant_opensim_flavoured_grid_is_logged_into_and_left() -> Result<(), TestError> {
        distant_stage("distant_opensim", ImitatedGrid::OpenSim).run(loads_then_quits)?;
        Ok(())
    }

    /// **A second login on Second Life's flavour** is admitted, and the viewer
    /// already in world is kicked, shows why, and quits from the notice.
    #[sl_e2e::stage_test]
    fn a_second_life_flavoured_second_login_kicks_the_viewer() -> Result<(), TestError> {
        stage("login_elsewhere_second_life", ImitatedGrid::SecondLife).run(
            async |stage: &Stage| {
                log_in_from_elsewhere(stage, ImitatedGrid::SecondLife).await?;
                stage.expect_quit("Alpha")?;
                ends_the_run(
                    stage
                        .viewer("Alpha")?
                        .ui()
                        .test_id("toast-button:Cancel")
                        .click()
                        .await,
                )
            },
        )?;
        Ok(())
    }

    /// **A second login on OpenSim's flavour** is refused, and kicks the
    /// viewer all the same. View IM & Chat puts the notice away and leaves the
    /// window open, and the menu's Quit then ends the run at once: there is
    /// no session left to log out of.
    #[sl_e2e::stage_test]
    fn an_opensim_flavoured_second_login_kicks_the_viewer() -> Result<(), TestError> {
        stage("login_elsewhere_opensim", ImitatedGrid::OpenSim).run(async |stage: &Stage| {
            log_in_from_elsewhere(stage, ImitatedGrid::OpenSim).await?;
            let alpha = &stage.viewer("Alpha")?;
            let view = alpha.ui().test_id("toast-button:OK");
            let _viewed = view.click().await?;
            let _gone = alpha.expect(&view).timeout(WAIT).to_be_hidden().await?;
            stage.expect_quit("Alpha")?;
            ends_the_run(alpha.press("Ctrl+Q").await)
        })?;
        Ok(())
    }

    /// The outcome of a request that ends the run at once: the viewer may
    /// exit before it answers, which the stage's teardown then holds to
    /// having been clean.
    fn ends_the_run<T>(asked: Result<T, DriverError>) -> Result<(), BodyError> {
        match asked {
            Ok(_) | Err(DriverError::Closed { .. }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
