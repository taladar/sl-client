//! End-to-end tests for the RLVa console and windows
//! ([[test-e2e-sweep-rlv]]): the console runs a typed `@`-command exactly as a
//! worn object's would, so each test types commands into it on one fake-grid
//! viewer and reads back the console's report line and the state the command
//! changed — through the windows, the menu, the environment and the agent.
//!
//! - the RLVa menu is greyed until the master switch turns RLV on; the console
//!   reports each command of a line; the Restrictions and Locks windows list
//!   what the console holds; closing the console lifts all of it;
//! - the Strings window edits a string, keeps the edit across picks and puts
//!   the default back;
//! - `@setenv_ambient` turns the sky red and `@getenv_ambient` reads it back,
//!   World ▸ Environment ▸ Use Shared Environment takes it back, and `@setrot`
//!   turns the avatar;
//! - `@setenv=n` greys the user's environment menu, and turning
//!   `RestrainedLoveNoSetEnv` on in the debug-settings editor releases it and
//!   refuses the next one while `@setenv_*` still applies;
//! - on Second Life, `@setenv_preset:<name>` and `@setenv_daycycle:<name>`
//!   search the Library's `Environments` folder each for its own kind: a sky
//!   name is no day cycle, and one name (Default) is two assets;
//! - on a live grid, a rezzed prim's script says `@version=<channel>` and
//!   `@fly=n` to its owner: it hears the viewer's reply on the channel, the
//!   Restrictions window lists `@fly` under its key, and once the prim is
//!   deleted the expiry pass lifts it;
//! - on a live grid, a prim worn on the skull from its pie owner-says
//!   `@detach=n,fly=n`: both are listed under its key at the skull and the
//!   Locks window holds its attachment lock, `@detach=y` releases the lock
//!   alone, and taking the prim off lifts `@fly`;
//! - on a live grid, a rezzed prim's script gives itself to its owner as the
//!   folder `#RLV/~e2egift`: the accepted gift is filed under `#RLV`, where
//!   the console's `@getinv` finds it, and on Second Life the script's
//!   `@notify` hears it accepted into RLV;
//! - under `@recvchat` and `@recvim` a stranger's nearby line is shown as the
//!   ellipsis and an IM as the user's own blocked-IM string, its sender told
//!   with the remote string, and a conference invitation's line is censored;
//! - under `@tplure` a teleport offer raises no card and its sender is told,
//!   and under `@accepttp` one is accepted unasked;
//! - under `@tploc` a script's teleport permission is refused without a card,
//!   and the user is told.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::{assert_eq, assert_ne};
    use serde_json::json;
    use sl_automation_proto::{
        AutomationError, InventoryRoot, Locator, Probe, Role, WorldKind, WorldLocator,
    };
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_proto::{
        AgentKey, ChatSessionKind, ChatSource, ChatType, Event, ImDialog, ImSessionId,
        InventoryKey, InviteChannel, ObjectKey, RegionCoordinates, ScriptPermissionRequest,
        ScriptPermissions, ServerEvent, Uuid, Vector,
    };
    use sl_viewer_driver::{UiLocator, Viewer};

    use crate::objects::test as objects;
    use crate::sit::test as sit;
    use crate::two_avatars::test as two_avatars;
    use crate::wear::test as wear;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long a command's effect may take to reach the state it changes.
    const WAIT: Duration = Duration::from_secs(30);

    /// The RLVa console's floater id.
    const CONSOLE: &str = "rlv-console";

    /// The Restrictions window's floater id.
    const BEHAVIOURS: &str = "rlv-behaviours";

    /// The Locks window's floater id.
    const LOCKS: &str = "rlv-locks";

    /// The Strings window's floater id.
    const STRINGS: &str = "rlv-strings";

    /// The debug-settings editor's floater id.
    const DEBUG_SETTINGS: &str = "debug_settings";

    /// The notification the master switch raises when it turns RLV on.
    const RLV_TOGGLED_ON: &str = "RLVaToggledOn";

    /// A one-viewer stage for `name`.
    fn stage(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
    }

    /// `text` as a Fluent placeable prints it: wrapped in the Unicode
    /// isolation marks that keep its direction its own.
    fn isolated(text: &str) -> String {
        format!("\u{2068}{text}\u{2069}")
    }

    /// A plural select placeable's text: `count noun`, with the count
    /// isolated inside the isolated selection.
    fn counted(count: u32, noun: &str) -> String {
        isolated(&format!("{} {noun}", isolated(&count.to_string())))
    }

    /// The RLVa menu's entry whose caption is `key`, while the menu is open.
    fn rlva_entry(alpha: &Viewer, key: &str) -> UiLocator {
        alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key(key))
    }

    /// Open the RLVa menu, let `check` judge it, and close it again.
    async fn with_rlva_menu<F>(alpha: &Viewer, check: F) -> Result<(), BodyError>
    where
        F: AsyncFnOnce(&Viewer) -> Result<(), BodyError>,
    {
        let _menu = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-bar-rlva"))
            .click()
            .await?;
        check(alpha).await?;
        alpha.press("Escape").await?;
        let _closed = alpha
            .expect(&rlva_entry(alpha, "menu-bar-enable-rlva"))
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// Turn RLV on with the RLVa menu's master switch, and answer the notice
    /// that says it took effect.
    async fn enable_rlv(alpha: &Viewer) -> Result<(), BodyError> {
        let _on = alpha
            .menu_path(&["menu-bar-rlva", "menu-bar-enable-rlva"])
            .await?;
        let _shown = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show(RLV_TOGGLED_ON)
            .await?;
        let _answered = alpha.ui().test_id("toast-button:OK").click().await?;
        Ok(())
    }

    /// Open `floater` by the menu `path` that reaches it, and wait for it.
    async fn open_rlva_window(
        alpha: &Viewer,
        path: &[&str],
        floater: &str,
    ) -> Result<(), BodyError> {
        let _opened = alpha.menu_path(path).await?;
        let _shown = alpha
            .expect(&alpha.ui().window(floater))
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// Close `floater` with its own close button, and wait for it to go.
    async fn close_window(alpha: &Viewer, floater: &str) -> Result<(), BodyError> {
        let window = alpha.ui().window(floater);
        let _closed = window.button_key("floater-chrome-close").click().await?;
        let _hidden = alpha.expect(&window).to_be_hidden().await?;
        Ok(())
    }

    /// Open the console from the RLVa menu.
    async fn open_console(alpha: &Viewer) -> Result<(), BodyError> {
        open_rlva_window(alpha, &["menu-bar-rlva", "menu-bar-console"], CONSOLE).await
    }

    /// Type `line` into the console and press Enter.
    async fn run(alpha: &Viewer, line: &str) -> Result<(), BodyError> {
        let field = alpha
            .ui()
            .window(CONSOLE)
            .test_id("rlv-console-input:field");
        let _typed = field.fill(line).await?;
        field.press("Enter").await?;
        Ok(())
    }

    /// Wait until the console's transcript shows a line that is exactly
    /// `text`.
    async fn expect_line(alpha: &Viewer, text: &str) -> Result<(), BodyError> {
        let line = alpha
            .ui()
            .window(CONSOLE)
            .get(Locator::test_id("rlv-console-line").named(text));
        let _shown = alpha.expect(&line).timeout(WAIT).to_be_visible().await?;
        Ok(())
    }

    /// Type a refused command far longer than the console is wide, and check
    /// its echo is drawn whole: wrapped onto several lines inside the window,
    /// not cut at the window's edge. A refused command holds nothing, so the
    /// stage's counts are untouched.
    async fn expect_long_line_wraps(alpha: &Viewer) -> Result<(), BodyError> {
        let long = format!("@notacommand:{}=n", "abcdefgh".repeat(24));
        let echo = format!("> {long}");
        run(alpha, &long).await?;
        expect_line(alpha, &echo).await?;
        let console = alpha.ui().window(CONSOLE);
        let long_line = console
            .get(Locator::test_id("rlv-console-line").named(&echo))
            .node()
            .await?
            .bounds;
        let short_line = console
            .get(Locator::test_id("rlv-console-line").named("> @notacommand=n"))
            .node()
            .await?
            .bounds;
        let window = console.node().await?.bounds;
        if long_line.height < 2.0 * short_line.height {
            return Err(format!(
                "a {}-character line is {} px tall against one line's {} px: it did not wrap",
                echo.chars().count(),
                long_line.height,
                short_line.height
            )
            .into());
        }
        if long_line.x < window.x || long_line.x + long_line.width > window.x + window.width {
            return Err(format!(
                "the wrapped line {long_line:?} runs outside the console {window:?}"
            )
            .into());
        }
        Ok(())
    }

    // ---- The console, the menu, Restrictions and Locks -------------------

    /// **The RLVa menu and the windows onto the held state**: every entry
    /// below the master switch is greyed while RLV is off and live once it is
    /// on; the console reports each command of a line on its own line, the
    /// moment it is typed; the Restrictions window lists the restrictions and
    /// the Locks window the locks they make, each with a count; and closing
    /// the console lifts everything typed into it.
    #[sl_e2e::stage_test]
    fn the_rlva_windows_show_what_the_console_holds_until_it_closes() -> Result<(), TestError> {
        stage("rlva_windows").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            with_rlva_menu(alpha, async |alpha: &Viewer| {
                let _off = alpha
                    .expect(&rlva_entry(alpha, "menu-bar-enable-rlva"))
                    .to_be_unchecked()
                    .await?;
                for key in [
                    "menu-bar-console",
                    "menu-bar-restrictions",
                    "menu-bar-strings",
                ] {
                    let _greyed = alpha
                        .expect(&rlva_entry(alpha, key))
                        .to_be_disabled()
                        .await?;
                }
                Ok(())
            })
            .await?;
            enable_rlv(alpha).await?;
            with_rlva_menu(alpha, async |alpha: &Viewer| {
                let _on = alpha
                    .expect(&rlva_entry(alpha, "menu-bar-enable-rlva"))
                    .to_be_checked()
                    .await?;
                for key in [
                    "menu-bar-console",
                    "menu-bar-restrictions",
                    "menu-bar-strings",
                ] {
                    let _live = alpha
                        .expect(&rlva_entry(alpha, key))
                        .to_be_enabled()
                        .await?;
                }
                Ok(())
            })
            .await?;

            open_console(alpha).await?;
            run(alpha, "@fly=n").await?;
            expect_line(alpha, "> @fly=n").await?;
            expect_line(alpha, "INFO: @fly=n").await?;
            run(alpha, "@notacommand=n").await?;
            expect_line(alpha, "ERR: @notacommand=n (unknown command)").await?;
            expect_long_line_wraps(alpha).await?;
            run(alpha, "@remattach:chest=n,addoutfit:gloves=n").await?;
            expect_line(alpha, "INFO: @remattach:chest=n").await?;
            expect_line(alpha, "INFO: @addoutfit:gloves=n").await?;

            // The windows open over the console's input, so the commands
            // come first and the windows after.
            open_rlva_window(
                alpha,
                &["menu-bar-rlva", "menu-bar-restrictions"],
                BEHAVIOURS,
            )
            .await?;
            let behaviours = alpha.ui().window(BEHAVIOURS);
            let restriction =
                |part: &str| behaviours.get(Locator::role(Role::ListItem).name_containing(part));
            for held in ["fly", "remattach:chest", "addoutfit:gloves"] {
                let _listed = alpha.expect(&restriction(held)).to_be_visible().await?;
            }
            let count = behaviours.test_id("rlv-behaviours-count");
            let _counted = alpha
                .expect(&count)
                .to_have_text(&format!(
                    "{}, {}, from {}",
                    counted(3, "restrictions"),
                    counted(0, "exceptions"),
                    counted(1, "object")
                ))
                .await?;
            close_window(alpha, BEHAVIOURS).await?;

            open_rlva_window(
                alpha,
                &["menu-bar-rlva", "menu-bar-debug", "menu-bar-locks"],
                LOCKS,
            )
            .await?;
            let locks = alpha.ui().window(LOCKS);
            for (kind, target) in [("Attachment point", "chest"), ("Wearable layer", "gloves")] {
                let row =
                    locks.get(Locator::role(Role::ListItem).name_containing(format!("{kind} ")));
                let _locked = alpha.expect(&row).to_contain_text(target).await?;
            }
            let _counted = alpha
                .expect(&locks.test_id("rlv-locks-count"))
                // The select is the whole message, so it is not isolated
                // again.
                .to_have_text(&format!("{} locks in force", isolated("2")))
                .await?;
            close_window(alpha, LOCKS).await?;

            // The console issues as the agent, so nothing else could ever lift
            // what it holds: closing it does.
            close_window(alpha, CONSOLE).await?;
            open_rlva_window(
                alpha,
                &["menu-bar-rlva", "menu-bar-restrictions"],
                BEHAVIOURS,
            )
            .await?;
            let _lifted = alpha
                .expect(&count)
                .to_have_text(&format!(
                    "{}, {}, from {}",
                    counted(0, "restrictions"),
                    counted(0, "exceptions"),
                    counted(0, "objects")
                ))
                .await?;
            let _gone = alpha.expect(&restriction("fly")).to_be_detached().await?;
            Ok(())
        })?;
        Ok(())
    }

    // ---- Strings ----------------------------------------------------------

    /// The string the Strings window shows first, and its default wording.
    const FIRST_STRING: (&str, &str) = (
        "Blocked incoming IM message (local)",
        "*** IM blocked by your viewer",
    );

    /// The string after it in the picker.
    const SECOND_STRING: &str = "Blocked incoming IM message (remote)";

    /// **Strings**: an edit to a string is kept — picking another string and
    /// coming back shows the edit, not the default — and Restore default puts
    /// the reference's wording back.
    #[sl_e2e::stage_test]
    fn the_strings_window_keeps_an_edit_and_restores_the_default() -> Result<(), TestError> {
        stage("rlva_strings").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_rlva_window(alpha, &["menu-bar-rlva", "menu-bar-strings"], STRINGS).await?;
            let strings = alpha.ui().window(STRINGS);
            let picker = strings.test_id("rlv-strings-picker:combo");
            let value = strings.test_id("rlv-strings-value:field");
            let (label, default) = FIRST_STRING;
            let _first = alpha.expect(&picker).to_have_text(label).await?;
            let _default = alpha.expect(&value).to_have_text(default).await?;

            let edited = "*** Not reading IMs right now";
            let _typed = value.fill(edited).await?;
            let option = |label: &str| Locator::role(Role::ListItem).named(label);
            let _other = picker.select_option(option(SECOND_STRING)).await?;
            let _moved = alpha.expect(&picker).to_have_text(SECOND_STRING).await?;
            let _other_value = alpha
                .expect(&value)
                .to_contain_text("prevented from reading your instant messages")
                .await?;
            let _back = picker.select_option(option(label)).await?;
            let _kept = alpha.expect(&value).to_have_text(edited).await?;

            let _restored = strings.button_key("rlv-strings-restore").click().await?;
            let _default_again = alpha.expect(&value).to_have_text(default).await?;
            Ok(())
        })?;
        Ok(())
    }

    // ---- Environment and @setrot ------------------------------------------

    /// The World ▸ Environment entry that drops the local sky.
    const USE_SHARED_ENVIRONMENT: [&str; 3] = [
        "menu-bar-world",
        "menu-bar-environment",
        "menu-bar-use-shared-environment",
    ];

    /// Whether a colour channel is off.
    fn none(channel: f32) -> bool {
        channel.abs() < f32::EPSILON
    }

    /// The ambient colour of the sky being drawn.
    async fn drawn_ambient(alpha: &Viewer) -> Result<[f32; 3], BodyError> {
        Ok(alpha
            .environment()
            .await?
            .sky
            .ok_or("the viewer draws no sky")?
            .ambient)
    }

    /// **Environment and heading commands**: `@setenv_ambient:1/0/0=force`
    /// puts a red local sky over the shared one and `@getenv_ambient` reads it
    /// back; Use Shared Environment takes the local sky away again; and
    /// `@setrot` turns the avatar to the heading it names (north for `0`).
    #[sl_e2e::stage_test]
    fn the_console_turns_the_sky_red_and_the_avatar_round() -> Result<(), TestError> {
        stage("rlv_environment").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_console(alpha).await?;

            let local_sky = alpha.expect_state(Probe::Environment).at("/local_sky");
            let _shared = local_sky.clone().to_equal(json!(false)).await?;
            run(alpha, "@getenv_ambient=2222").await?;
            expect_line(alpha, "INFO: @getenv_ambient=2222").await?;

            run(alpha, "@setenv_ambient:1/0/0=force").await?;
            expect_line(alpha, "INFO: @setenv_ambient:1/0/0=force").await?;
            let _local = local_sky
                .clone()
                .timeout(WAIT)
                .to_equal(json!(true))
                .await?;
            let red = drawn_ambient(alpha).await?;
            assert!(
                red[0] > 0.0 && none(red[1]) && none(red[2]),
                "the sky's ambient is pure red: {red:?}"
            );
            run(alpha, "@getenv_ambient=2222").await?;
            expect_line(alpha, "2222: 1.000000/0.000000/0.000000").await?;

            let heading = alpha.expect_state(Probe::Agent).at("/heading");
            run(alpha, "@setrot:0=force").await?;
            let _north = heading
                .clone()
                .timeout(WAIT)
                .to_equal(json!(core::f32::consts::FRAC_PI_2))
                .await?;
            // The option is the heading clockwise from north, so a quarter turn
            // faces east: a heading of zero.
            run(alpha, "@setrot:1.5707964=force").await?;
            let _east = heading.timeout(WAIT).to_equal(json!(0.0_f32)).await?;

            let _shared_again = alpha.menu_path(&USE_SHARED_ENVIRONMENT).await?;
            let _dropped = local_sky.timeout(WAIT).to_equal(json!(false)).await?;
            let shared = drawn_ambient(alpha).await?;
            assert!(
                shared[1] > 0.0 || shared[2] > 0.0,
                "the shared sky is drawn again, not the script's red: {shared:?}"
            );
            Ok(())
        })?;
        Ok(())
    }

    // ---- The camera ------------------------------------------------------

    /// The channel the console's `@getcam_*` queries answer on.
    const GETCAM_CHANNEL: i32 = 7362;

    /// How far the camera's eye is from where the agent stands, metres.
    async fn camera_distance(alpha: &Viewer) -> Result<f32, BodyError> {
        let agent = alpha.agent().await?;
        let eye = agent.camera_eye.ok_or("the viewer reports no camera eye")?;
        let position = agent.position.ok_or("the viewer reports no position")?;
        let [ex, ey, ez] = eye;
        let [px, py, pz] = position;
        Ok(((ex - px).powi(2) + (ey - py).powi(2) + (ez - pz).powi(2)).sqrt())
    }

    /// Wait until the camera's distance from the agent satisfies `holds`,
    /// failing with `what` and the last distance seen.
    async fn camera_distance_until(
        alpha: &Viewer,
        what: &str,
        holds: impl Fn(f32) -> bool,
    ) -> Result<f32, BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let distance = camera_distance(alpha).await?;
            if holds(distance) {
                return Ok(distance);
            }
            if started.elapsed() >= WAIT {
                return Err(
                    format!("{what}: the camera stayed {distance:.2} m from the agent").into(),
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// **The camera restrictions** ([[viewer-rlv-enforce-camera]]), typed into
    /// the console: `@setcam_avdistmax` pulls the third-person eye in to the
    /// distance it names from the avatar's head, and lets it out again when
    /// it goes; `@setcam_avdistmin` blocks mouselook, so `@setcam_mode` cannot
    /// force it, until it goes; and `@setcam_fov=force` sets the field of
    /// view `@getcam_fov` then reads back.
    #[sl_e2e::stage_test]
    fn the_console_holds_the_camera_close_and_out_of_mouselook() -> Result<(), TestError> {
        stage("rlv_camera").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_console(alpha).await?;

            // The default rear view is about three metres behind the head,
            // which is under a metre above where the agent stands.
            let free =
                camera_distance_until(alpha, "the default view", |distance| distance > 2.8).await?;
            run(alpha, "@setcam_avdistmax:1.5=n").await?;
            let _held =
                camera_distance_until(alpha, "@setcam_avdistmax:1.5", |distance| distance < 2.5)
                    .await?;
            run(alpha, "@setcam_avdistmax:1.5=y").await?;
            let _free_again = camera_distance_until(alpha, "the released maximum", |back| {
                (back - free).abs() < 0.3
            })
            .await?;

            let camera = alpha.expect_state(Probe::Agent).at("/camera");
            run(alpha, "@setcam_avdistmin:2=n").await?;
            run(alpha, "@setcam_mode:mouselook=force").await?;
            expect_line(alpha, "INFO: @setcam_mode:mouselook=force").await?;
            // Give a mouselook the chance to happen before saying it did not.
            tokio::time::sleep(Duration::from_secs(2)).await;
            let _refused = camera.clone().to_equal(json!("third_person")).await?;
            run(alpha, "@setcam_avdistmin:2=y").await?;
            run(alpha, "@setcam_mode:mouselook=force").await?;
            let _mouselook = camera
                .clone()
                .timeout(WAIT)
                .to_equal(json!("mouselook"))
                .await?;
            run(alpha, "@setcam_mode:thirdperson=force").await?;
            let _back = camera.timeout(WAIT).to_equal(json!("third_person")).await?;

            run(alpha, "@setcam_fov:0.5=force").await?;
            expect_line(alpha, "INFO: @setcam_fov:0.5=force").await?;
            let answered = alpha.ui().window(CONSOLE).get(
                Locator::test_id("rlv-console-line").named(format!("{GETCAM_CHANNEL}: 0.500")),
            );
            let started = tokio::time::Instant::now();
            loop {
                run(alpha, &format!("@getcam_fov={GETCAM_CHANNEL}")).await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                if answered.count().await? > 0 {
                    break;
                }
                if started.elapsed() >= WAIT {
                    return Err("@getcam_fov never read back the forced 0.5".into());
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    /// The texture a bare `@setcam_textures` draws the world with — the
    /// reference's `IMG_DEFAULT`.
    const DEFAULT_TEXTURE: Uuid = Uuid::from_u128(0xd211_4404_dd59_4a4d_8e6c_4935_9e91_bbf0);

    /// The texture the stage names in `@setcam_textures:<uuid>`.
    const NAMED_TEXTURE: Uuid = Uuid::from_u128(0x5e7c_a000_0000_4000_8000_0000_0000_0001);

    /// Wait until every volume (`pcode` 9) standing in `alpha`'s world, and
    /// at least one, reads `forced` as the texture its faces are drawn with.
    async fn every_volume_drawn_with(
        alpha: &Viewer,
        what: &str,
        forced: Option<Uuid>,
    ) -> Result<(), BodyError> {
        let objects = alpha.world().locator(WorldLocator::kind(WorldKind::Object));
        let started = tokio::time::Instant::now();
        loop {
            let volumes: Vec<_> = objects
                .nodes()
                .await?
                .into_iter()
                .filter(|node| node.pcode == 9)
                .collect();
            let astray: Vec<_> = volumes
                .iter()
                .filter(|node| node.forced_texture != forced)
                .collect();
            if !volumes.is_empty() && astray.is_empty() {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!(
                    "{what}: not every volume is drawn with {forced:?} after {WAIT:?} ({} \
                     volumes); these are not: {:?}",
                    volumes.len(),
                    astray
                        .iter()
                        .map(|node| (node.to_string(), node.forced_texture))
                        .collect::<Vec<_>>()
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// `@setcam_textures` typed into the console draws every object standing
    /// in the region with the default texture, then with the one its option
    /// names, and with their own again once it is lifted — each a rebuild of
    /// the scene's faces from the objects the session keeps.
    #[sl_e2e::stage_test]
    fn the_console_draws_the_world_with_a_forced_texture() -> Result<(), TestError> {
        stage("rlv_camera_textures").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_console(alpha).await?;
            every_volume_drawn_with(alpha, "before any restriction", None).await?;

            run(alpha, "@setcam_textures=n").await?;
            every_volume_drawn_with(alpha, "@setcam_textures", Some(DEFAULT_TEXTURE)).await?;
            run(alpha, "@setcam_textures=y").await?;
            every_volume_drawn_with(alpha, "the lifted @setcam_textures", None).await?;

            run(alpha, &format!("@setcam_textures:{NAMED_TEXTURE}=n")).await?;
            every_volume_drawn_with(alpha, "@setcam_textures:<uuid>", Some(NAMED_TEXTURE)).await?;
            run(alpha, &format!("@setcam_textures:{NAMED_TEXTURE}=y")).await?;
            every_volume_drawn_with(alpha, "the lifted @setcam_textures:<uuid>", None).await?;
            Ok(())
        })?;
        Ok(())
    }

    /// A pixel the red vision sphere drew.
    fn sphere_red(pixel: [u8; 3]) -> bool {
        let [red, green, blue] = pixel;
        red > 200 && green < 40 && blue < 40
    }

    /// A pixel of the catalogue's red-and-green checker, drawn untinted.
    fn checker_cell(pixel: [u8; 3]) -> bool {
        let [red, green, blue] = pixel;
        blue < 60 && (red > 180 && green < 60 || green > 180 && red < 60)
    }

    /// The share of the screenshot at `path`, in percent, that `class`
    /// accepts.
    fn percent_of(path: &std::path::Path, class: fn([u8; 3]) -> bool) -> Result<usize, BodyError> {
        let image = image::open(path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?
            .to_rgb8();
        let total = image.pixels().len().max(1);
        let matching = image.pixels().filter(|pixel| class(pixel.0)).count();
        Ok(matching
            .saturating_mul(100)
            .checked_div(total)
            .unwrap_or_default())
    }

    /// Screenshot `alpha` until at least (`more`) or less than (`!more`)
    /// `percent` of the frame is what `class` accepts, failing with `what`.
    async fn frame_until(
        stage: &Stage,
        alpha: &Viewer,
        what: &str,
        class: fn([u8; 3]) -> bool,
        more: bool,
        percent: usize,
    ) -> Result<(), BodyError> {
        let artifacts = stage.artifacts("Alpha")?.to_path_buf();
        let started = tokio::time::Instant::now();
        loop {
            let shot = alpha
                .screenshot(&artifacts.join(format!("{what}.png")), None)
                .await?;
            let share = percent_of(&shot.path, class)?;
            if (share >= percent) == more {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("{what}: {share}% of the frame matches").into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// **The vision sphere** ([[viewer-rlv-vision-render]]), typed into the
    /// console: `@setsphere` with its defaults reaches everything beyond the
    /// avatar at full strength, so a red `color` paints the whole world red
    /// behind the interface, and lifting it gives the world back.
    #[sl_e2e::stage_test]
    fn the_console_paints_the_world_with_a_vision_sphere() -> Result<(), TestError> {
        stage("rlv_vision_sphere").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_console(alpha).await?;
            frame_until(stage, alpha, "sphere-before", sphere_red, false, 5).await?;
            run(alpha, "@setsphere=n,setsphere_color:1/0/0=force").await?;
            frame_until(stage, alpha, "sphere-held", sphere_red, true, 50).await?;
            run(alpha, "@setsphere=y").await?;
            frame_until(stage, alpha, "sphere-lifted", sphere_red, false, 5).await?;
            Ok(())
        })?;
        Ok(())
    }

    /// **The screen overlay** ([[viewer-rlv-vision-render]]), typed into the
    /// console: `@setoverlay` with the catalogue's checker as its texture
    /// covers the world view with it once it decodes, and lifting it takes
    /// it away.
    #[sl_e2e::stage_test]
    fn the_console_lays_an_overlay_over_the_world() -> Result<(), TestError> {
        let catalogue = sl_fake_grid::fixtures::scenarios::scenario("catalogue")
            .ok_or("the catalogue scenario is not registered")?
            .dress(sl_fake_grid::RegionConfig::default());
        let checker = sl_fake_grid::fixtures::catalogue::CHECKER_TEXTURE.uuid();
        stage("rlv_vision_overlay")
            .region(catalogue)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                enable_rlv(alpha).await?;
                open_console(alpha).await?;
                frame_until(stage, alpha, "overlay-before", checker_cell, false, 20).await?;
                run(
                    alpha,
                    &format!("@setoverlay=n,setoverlay_texture:{checker}=force"),
                )
                .await?;
                frame_until(stage, alpha, "overlay-held", checker_cell, true, 50).await?;
                run(alpha, "@setoverlay=y").await?;
                frame_until(stage, alpha, "overlay-lifted", checker_cell, false, 20).await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Library presets by name -----------------------------------------

    /// How long the Library's `Environments` folder may take to be fetched
    /// and indexed after login, before a name in it resolves.
    const LIBRARY_WAIT: Duration = Duration::from_secs(120);

    /// Type `command` into the console until it is accepted, and return when
    /// it is. A library name is refused (`bad option`) until the Library's
    /// `Environments` folder has been fetched, which the viewer starts at
    /// login and which takes a live grid a while. The console reports a
    /// command lower-cased, as the reference parses it.
    async fn run_until_accepted(alpha: &Viewer, command: &str) -> Result<(), BodyError> {
        let accepted = alpha.ui().window(CONSOLE).get(
            Locator::test_id("rlv-console-line").named(format!("INFO: {}", command.to_lowercase())),
        );
        let started = std::time::Instant::now();
        loop {
            run(alpha, command).await?;
            if alpha
                .expect(&accepted)
                .timeout(Duration::from_secs(5))
                .to_be_visible()
                .await
                .is_ok()
            {
                return Ok(());
            }
            if started.elapsed() >= LIBRARY_WAIT {
                return Err(format!(
                    "{command} was never accepted in {LIBRARY_WAIT:?}: the Library's \
                     Environments folder holds no such name"
                )
                .into());
            }
        }
    }

    /// **Library presets by name**, on Second Life, whose Library holds an
    /// `Environments` folder (skies, day cycles and water in sub-folders):
    ///
    /// - `@setenv_preset:Sunrise` finds the *sky* called Sunrise and pins it;
    /// - `@setenv_daycycle:Sunrise` is refused, because the Library has no
    ///   *day cycle* of that name and the search never falls back to the sky;
    /// - `@setenv_daycycle:Default` installs the day cycle called Default and
    ///   drops the pinned sky, and `@setenv_preset:Default` then pins the sky
    ///   called Default over it — two different assets of one name;
    /// - Use Shared Environment empties the local layer.
    ///
    /// OpenSim's library has no such folder, and the fake grid's none either.
    #[sl_e2e::stage_test]
    fn library_presets_resolve_by_name_within_their_own_kind() -> Result<(), TestError> {
        stage("rlv_library_environments")
            .needs(Need::SecondLife(
                "the Library's Environments folder: a Sunrise sky, a Default sky and day cycle",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                enable_rlv(alpha).await?;
                open_console(alpha).await?;
                let environment = alpha.expect_state(Probe::Environment);

                run_until_accepted(alpha, "@setenv_preset:Sunrise=force").await?;
                let _pinned = environment
                    .clone()
                    .at("/local/sky/asset")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let sunrise = alpha.environment().await?;
                assert!(sunrise.local_sky, "the preset is a fixed local sky");
                assert_eq!(
                    sunrise.local.day, None,
                    "a preset pins a sky, not a day cycle"
                );
                let sunrise_sky = sunrise
                    .local
                    .sky
                    .as_ref()
                    .and_then(|track| track.asset)
                    .ok_or("the pinned sky names its asset")?;

                run(alpha, "@setenv_daycycle:Sunrise=force").await?;
                expect_line(alpha, "ERR: @setenv_daycycle:sunrise=force (bad option)").await?;
                assert_eq!(
                    alpha.environment().await?.local,
                    sunrise.local,
                    "a refused day cycle leaves the pinned sky alone"
                );

                run_until_accepted(alpha, "@setenv_daycycle:Default=force").await?;
                let _day = environment
                    .clone()
                    .at("/local/day/asset")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let day = alpha.environment().await?;
                let default_day = day
                    .local
                    .day
                    .as_ref()
                    .and_then(|track| track.asset)
                    .ok_or("the day cycle names its asset")?;
                assert_eq!(
                    day.local.sky, None,
                    "the day cycle replaces the pinned sky: {:?}",
                    day.local
                );
                assert!(!day.local_sky, "a running day cycle is no fixed sky");

                run_until_accepted(alpha, "@setenv_preset:Default=force").await?;
                let _sky = environment
                    .clone()
                    .at("/local/sky/asset")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let both = alpha.environment().await?.local;
                let default_sky = both
                    .sky
                    .as_ref()
                    .and_then(|track| track.asset)
                    .ok_or("the pinned sky names its asset")?;
                assert_ne!(
                    default_sky, default_day,
                    "the sky called Default is not the day cycle called Default"
                );
                assert_ne!(default_sky, sunrise_sky, "Default is not Sunrise");
                assert_eq!(
                    both.day.as_ref().and_then(|track| track.asset),
                    Some(default_day),
                    "a sky pinned over the day cycle leaves the cycle in place"
                );

                let _shared = alpha.menu_path(&USE_SHARED_ENVIRONMENT).await?;
                let _dropped = environment
                    .at("/local")
                    .timeout(WAIT)
                    .to_be_absent()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- @setenv=n and RestrainedLoveNoSetEnv ----------------------------

    /// The debug setting that takes `@setenv=n` out of the language.
    const NO_SET_ENV: &str = "RestrainedLoveNoSetEnv";

    /// Open World ▸ Environment, see Use Shared Environment `enabled` or not,
    /// and close the menus again.
    async fn expect_environment_menu(alpha: &Viewer, enabled: bool) -> Result<(), BodyError> {
        let _menu = alpha
            .menu_path(&["menu-bar-world", "menu-bar-environment"])
            .await?;
        let entry = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-bar-use-shared-environment"));
        let _state = if enabled {
            alpha.expect(&entry).to_be_enabled().await?
        } else {
            alpha.expect(&entry).to_be_disabled().await?
        };
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _closed = alpha.expect(&entry).to_be_detached().await?;
        Ok(())
    }

    /// **`@setenv=n` and `RestrainedLoveNoSetEnv`**: a held `@setenv=n` greys
    /// the user's own environment menu; turning the setting on in the
    /// debug-settings editor releases it and says so, the next `@setenv=n` is
    /// refused as turned off in the user's settings, `@getdebug_*` reads the
    /// setting back, and a `@setenv_*` force command still applies.
    #[sl_e2e::stage_test]
    fn no_set_env_releases_and_refuses_setenv_but_not_the_force_commands() -> Result<(), TestError>
    {
        stage("rlv_no_set_env").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_console(alpha).await?;
            run(alpha, "@getdebug_restrainedlovenosetenv=2222").await?;
            expect_line(alpha, "2222: 0").await?;
            run(alpha, "@setenv=n").await?;
            expect_line(alpha, "INFO: @setenv=n").await?;
            expect_environment_menu(alpha, false).await?;

            alpha.press("Ctrl+Alt+Shift+S").await?;
            let editor = alpha.ui().window(DEBUG_SETTINGS);
            let _open = alpha.expect(&editor).to_be_visible().await?;
            let _searched = editor
                .test_id("debug-settings:field")
                .fill("nosetenv")
                .await?;
            let _picked = editor
                .get(Locator::role(Role::ListItem).named(NO_SET_ENV))
                .click()
                .await?;
            let value =
                editor.get(Locator::role(Role::Checkbox).name_key("debug-settings-value-name"));
            value.check().await?;
            alpha.press("Ctrl+Alt+Shift+S").await?;
            let _closed = alpha.expect(&editor).to_be_hidden().await?;

            let released = alpha.ui().window(CONSOLE).get(
                Locator::test_id("rlv-console-line").name_containing("@setenv=n is now refused"),
            );
            let _said = alpha
                .expect(&released)
                .timeout(WAIT)
                .to_be_visible()
                .await?;
            expect_environment_menu(alpha, true).await?;
            run(alpha, "@setenv=n").await?;
            expect_line(alpha, "ERR: @setenv=n (turned off in your settings)").await?;
            run(alpha, "@getdebug_restrainedlovenosetenv=2222").await?;
            expect_line(alpha, "2222: 1").await?;
            run(alpha, "@setenv_ambient:0/1/0=force").await?;
            expect_line(alpha, "INFO: @setenv_ambient:0/1/0=force").await?;
            let _local = alpha
                .expect_state(Probe::Environment)
                .at("/local_sky")
                .timeout(WAIT)
                .to_equal(json!(true))
                .await?;
            let green = drawn_ambient(alpha).await?;
            assert!(
                none(green[0]) && green[1] > 0.0 && none(green[2]),
                "the force command still reached the sky: {green:?}"
            );
            Ok(())
        })?;
        Ok(())
    }

    // ---- A rezzed object's commands, live ---------------------------------

    /// The name of the prim that speaks RLV (with the run's stamp).
    const SPEAKER: &str = "Speaks RLV";

    /// The channel the speaker's `@version` asks the reply on.
    const VERSION_CHANNEL: i32 = 7357;

    /// The speaker's script, one line, as the editor is typed into key by
    /// key. It listens on [`VERSION_CHANNEL`] to its owner alone, says
    /// `@version` on it and `@fly=n` to its owner, and says back to its owner
    /// whatever it hears there, after [`HEARD`].
    const SPEAKER_SCRIPT: &str = "integer CH = 7357; default { state_entry() { \
        llListen(CH, \"\", llGetOwner(), \"\"); llOwnerSay(\"@version=\" + (string)CH); \
        llOwnerSay(\"@fly=n\"); } listen(integer channel, string name, key id, string said) { \
        llOwnerSay(\"RV|\" + said); } }";

    /// What every line the speaker says back starts with.
    const HEARD: &str = "RV|";

    /// What the legacy `@version` reply starts with: the viewer's name for
    /// itself, before the version numbers.
    const VERSION_REPLY: &str = "RestrainedLife viewer v";

    /// How long the speaker's script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// How long the handshake is given to come round: the owner-say to the
    /// viewer, its reply on the channel, the script's owner-say back.
    const ANSWERED_WITHIN: Duration = Duration::from_secs(60);

    /// The Restrictions window's count with `restrictions` held by `objects`.
    fn held(restrictions: u32, objects: u32) -> String {
        /// `noun`, or its plural with `s` unless `count` is one.
        fn noun(count: u32, noun: &str) -> String {
            if count == 1 {
                noun.to_owned()
            } else {
                format!("{noun}s")
            }
        }
        format!(
            "{}, {}, from {}",
            counted(restrictions, &noun(restrictions, "restriction")),
            counted(0, "exceptions"),
            counted(objects, &noun(objects, "object"))
        )
    }

    /// Everything the speaker has said back to its owner so far.
    async fn speaker_said(alpha: &Viewer) -> Result<Vec<String>, BodyError> {
        Ok(alpha
            .conversations()
            .await?
            .into_iter()
            .flat_map(|conversation| conversation.lines)
            .filter(|line| line.text.contains(HEARD))
            .map(|line| line.text)
            .collect())
    }

    /// Wait until the speaker has said back the viewer's `@version` reply,
    /// and return that line.
    async fn version_heard(alpha: &Viewer) -> Result<String, BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let said = speaker_said(alpha).await?;
            if let Some(line) = said.iter().find(|line| line.contains(VERSION_REPLY)) {
                return Ok(line.clone());
            }
            if started.elapsed() >= ANSWERED_WITHIN {
                return Err(format!(
                    "the speaker heard no @version reply on channel {VERSION_CHANNEL} within \
                     {ANSWERED_WITHIN:?}; it said {said:?}"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// The Restrictions window's row held by `object`, whose issuer column
    /// names its key.
    fn held_by(alpha: &Viewer, object: Uuid) -> UiLocator {
        alpha
            .ui()
            .window(BEHAVIOURS)
            .get(Locator::role(Role::ListItem).name_containing(object.to_string()))
    }

    /// **A rezzed object's commands, live** ([[viewer-rlv-command-intake]]):
    /// with RLV on, the avatar rezzes a prim at the spot a map teleport
    /// reaches on its grid, and writes a script into it that says
    /// `@version=<channel>` and `@fly=n` to its owner
    /// (`SL_E2E_GRID=opensim|aditi`; the fake grid runs no scripts, and
    /// `fake_grid_rlv_commands` holds the intake over its UDP). The viewer's
    /// reply is chatted on the channel, where the script hears it and says it
    /// back; the Restrictions window lists `@fly` held by the prim's key. Then
    /// the prim is deleted, which no object announces, and the expiry pass
    /// lifts what it held: the window counts nothing. The prim is deleted also
    /// when a check failed.
    #[sl_e2e::stage_test]
    fn a_rezzed_objects_handshake_is_answered_and_its_restriction_expires_with_it()
    -> Result<(), TestError> {
        stage("rlv_rezzed_object")
            .needs(Need::LiveGrid(
                "a script that speaks RLV to its owner (the fake grid runs none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                enable_rlv(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let speaker = objects::the_selected_prim(alpha).await?;
                let prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(speaker))
                    .timeout(WAIT);
                let spoke: Result<(), BodyError> = async {
                    let _name = objects::name_it(stage, alpha, &build, SPEAKER).await?;
                    objects::write_a_script(alpha, &build, SPEAKER_SCRIPT).await?;
                    let editor = objects::the_new_script_editor(alpha);
                    let saved =
                        editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
                    let _compiled = alpha
                        .expect(&saved)
                        .timeout(COMPILED_WITHIN)
                        .to_be_visible()
                        .await?;
                    let _closed = editor.button_key("floater-chrome-close").click().await?;
                    let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                    alpha.press("Escape").await?;
                    alpha.press("Escape").await?;
                    alpha.press("Ctrl+B").await?;
                    let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;

                    let heard = version_heard(alpha).await?;
                    tracing::info!(heard, "the speaker heard the @version reply");
                    assert!(
                        heard.contains("(RLVa "),
                        "the @version reply names no RLVa version: {heard:?}"
                    );
                    open_rlva_window(
                        alpha,
                        &["menu-bar-rlva", "menu-bar-restrictions"],
                        BEHAVIOURS,
                    )
                    .await?;
                    let _listed = alpha
                        .expect(&held_by(alpha, speaker))
                        .timeout(WAIT)
                        .to_contain_text("fly")
                        .await?;
                    let _counted = alpha
                        .expect(
                            &alpha
                                .ui()
                                .window(BEHAVIOURS)
                                .test_id("rlv-behaviours-count"),
                        )
                        .to_have_text(&held(1, 1))
                        .await?;
                    close_window(alpha, BEHAVIOURS).await
                }
                .await;

                // Deleted however the checks went, so that nothing is left
                // standing for the next run.
                if alpha.ui().window(BEHAVIOURS).is_visible().await? {
                    close_window(alpha, BEHAVIOURS).await?;
                }
                objects::pie(alpha, &prim, &objects::DELETE).await?;
                let _deleted = alpha
                    .expect_world(&prim)
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                spoke?;

                open_rlva_window(
                    alpha,
                    &["menu-bar-rlva", "menu-bar-restrictions"],
                    BEHAVIOURS,
                )
                .await?;
                let _lifted = alpha
                    .expect(
                        &alpha
                            .ui()
                            .window(BEHAVIOURS)
                            .test_id("rlv-behaviours-count"),
                    )
                    .timeout(WAIT)
                    .to_have_text(&held(0, 0))
                    .await?;
                let _gone = alpha
                    .expect(&held_by(alpha, speaker))
                    .to_be_detached()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- A worn object's commands, live -----------------------------------

    /// The name of the worn prim that locks itself on (with the run's stamp).
    const COLLAR: &str = "Locks Itself On";

    /// The channel the collar hears its owner on.
    const COLLAR_CHANNEL: i32 = 7358;

    /// What the owner says on [`COLLAR_CHANNEL`] to have the collar let go.
    const UNLOCK: &str = "unlock";

    /// What the owner says on [`COLLAR_CHANNEL`] to have the collar take
    /// itself off.
    const DROP: &str = "drop";

    /// What the collar says back, after [`HEARD`], each time it is worn.
    const WORN: &str = "worn";

    /// How long the re-attach watchdog is given to put the collar back: the
    /// 15 s it waits for the simulator to save the object, a 10 s tick, and
    /// the wear itself.
    const PUT_BACK_WITHIN: Duration = Duration::from_secs(90);

    /// The collar's script, one line. Once worn it listens on
    /// [`COLLAR_CHANNEL`] to its owner alone, owner-says `@detach=n` and
    /// `@fly=n` in one line and says back [`WORN`]; when it hears [`UNLOCK`]
    /// it owner-says `@detach=y`, when it hears [`DROP`] it takes itself off
    /// (`llDetachFromAvatar`, the attach permission an attachment's owner
    /// grants without asking), and it says back to its owner whatever it
    /// hears, after [`HEARD`]. Rezzed, it says nothing.
    const COLLAR_SCRIPT: &str = "integer CH = 7358; default { attach(key id) { if (id) { \
        llListen(CH, \"\", llGetOwner(), \"\"); llOwnerSay(\"@detach=n,fly=n\"); \
        llOwnerSay(\"RV|worn\"); } } \
        listen(integer channel, string name, key id, string said) { \
        if (said == \"unlock\") llOwnerSay(\"@detach=y\"); \
        if (said == \"drop\") llRequestPermissions(llGetOwner(), PERMISSION_ATTACH); \
        llOwnerSay(\"RV|\" + said); } \
        run_time_permissions(integer perms) { \
        if (perms & PERMISSION_ATTACH) llDetachFromAvatar(); } }";

    /// The full ids of everything the own avatar wears on the skull.
    async fn on_the_skull(alpha: &Viewer) -> Result<Vec<Uuid>, BodyError> {
        Ok(alpha
            .world()
            .locator(WorldLocator::kind(WorldKind::Attachment).own(true))
            .nodes()
            .await?
            .into_iter()
            .filter(|node| node.attachment_point == Some(wear::SKULL))
            .map(|node| node.full_id)
            .collect())
    }

    /// Wait until the collar, which took itself off while `@detach=n` held it,
    /// is worn on the skull again — put back by the re-attach watchdog — and
    /// return its full id, which a wear from inventory may have renewed.
    /// `already` is what the skull held besides the collar before it came
    /// off, never taken for it.
    async fn put_back_on(alpha: &Viewer, was: Uuid, already: &[Uuid]) -> Result<Uuid, BodyError> {
        let gone = alpha
            .world()
            .locator(WorldLocator::full_id(was))
            .timeout(WAIT);
        let _off = alpha
            .expect_world(&gone)
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        let started = tokio::time::Instant::now();
        loop {
            let worn_twice = speaker_said(alpha)
                .await?
                .iter()
                .filter(|line| line.contains(&format!("{HEARD}{WORN}")))
                .count()
                >= 2;
            // An attachment carries no name until it is selected, so the
            // collar is the own one on the skull that was not there before.
            let skull = on_the_skull(alpha).await?;
            if worn_twice && let Some(&back) = skull.iter().find(|id| !already.contains(id)) {
                return Ok(back);
            }
            if started.elapsed() >= PUT_BACK_WITHIN {
                return Err(format!(
                    "the locked collar was not put back on the skull within \
                     {PUT_BACK_WITHIN:?}: worn again {worn_twice}, on the skull {skull:?} \
                     beside {already:?}"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// The rows of `floater` held by `object` worn on the skull: the issuer
    /// column names its key and the point it hangs from.
    fn held_on_the_skull(alpha: &Viewer, floater: &str, object: Uuid) -> UiLocator {
        alpha
            .ui()
            .window(floater)
            .get(Locator::role(Role::ListItem).name_containing(format!("{object} (skull)")))
    }

    /// The Locks window's count with `locks` in force.
    fn in_force(locks: u32) -> String {
        // The select is the whole message, so it is not isolated again.
        let noun = if locks == 1 { "lock" } else { "locks" };
        format!("{} {noun} in force", isolated(&locks.to_string()))
    }

    /// Open the Locks window, wait for its count to read `locks` in force,
    /// let `check` judge the rest, and close it again.
    async fn with_locks<F>(alpha: &Viewer, locks: u32, check: F) -> Result<(), BodyError>
    where
        F: AsyncFnOnce(&Viewer) -> Result<(), BodyError>,
    {
        open_rlva_window(
            alpha,
            &["menu-bar-rlva", "menu-bar-debug", "menu-bar-locks"],
            LOCKS,
        )
        .await?;
        let _counted = alpha
            .expect(&alpha.ui().window(LOCKS).test_id("rlv-locks-count"))
            .timeout(WAIT)
            .to_have_text(&in_force(locks))
            .await?;
        check(alpha).await?;
        close_window(alpha, LOCKS).await
    }

    /// Open the Restrictions window, wait for its count to read
    /// `restrictions` held by `objects`, let `check` judge the rest, and close
    /// it again.
    async fn with_restrictions<F>(
        alpha: &Viewer,
        restrictions: u32,
        objects: u32,
        check: F,
    ) -> Result<(), BodyError>
    where
        F: AsyncFnOnce(&Viewer) -> Result<(), BodyError>,
    {
        open_rlva_window(
            alpha,
            &["menu-bar-rlva", "menu-bar-restrictions"],
            BEHAVIOURS,
        )
        .await?;
        let _counted = alpha
            .expect(
                &alpha
                    .ui()
                    .window(BEHAVIOURS)
                    .test_id("rlv-behaviours-count"),
            )
            .timeout(WAIT)
            .to_have_text(&held(restrictions, objects))
            .await?;
        check(alpha).await?;
        close_window(alpha, BEHAVIOURS).await
    }

    /// Wait until the collar has said back `line`, which its owner said on
    /// its channel.
    async fn collar_heard(alpha: &Viewer, line: &str) -> Result<(), BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let said = speaker_said(alpha).await?;
            if said
                .iter()
                .any(|heard| heard.contains(&format!("{HEARD}{line}")))
            {
                return Ok(());
            }
            if started.elapsed() >= ANSWERED_WITHIN {
                return Err(format!(
                    "the collar never said back {line:?} within {ANSWERED_WITHIN:?}; it said \
                     {said:?}"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Say `line` on `channel` in the nearby-chat bar, and give the keyboard
    /// back to the world, where a shortcut such as Ctrl+I opens a window
    /// rather than typing into the bar.
    async fn say_on(alpha: &Viewer, channel: i32, line: &str) -> Result<(), BodyError> {
        let bar = alpha.ui().test_id("nearby-chat-bar").role(Role::Textbox);
        let _typed = bar.fill(&format!("/{channel} {line}")).await?;
        bar.press("Enter").await?;
        alpha.press("Escape").await?;
        Ok(())
    }

    /// **A worn object's commands, live** ([[viewer-rlv-command-intake]],
    /// [[viewer-rlv-locks]]): with RLV on, the avatar rezzes a prim, writes a
    /// script into it and wears it on the skull from its pie
    /// ([[viewer-object-wear-attach]]) (`SL_E2E_GRID=opensim|aditi`; the fake
    /// grid runs no scripts). Worn, the script owner-says `@detach=n,fly=n`:
    /// the Restrictions window lists both held by the prim's key at the
    /// skull, which the viewer knows only from the world mirror's attachment,
    /// and the Locks window counts the one attachment lock a bare
    /// `@detach=n` makes. Locked, the Worn tab greys its Detach, and when the
    /// owner says `drop` the script takes the prim off anyway: the re-attach
    /// watchdog ([[viewer-rlv-enforce-forced-actions]]) wears it again on the
    /// skull, where it locks itself once more. The owner says `unlock` on the
    /// collar's channel and the script owner-says `@detach=y`: the lock goes
    /// and `@fly` stays. Taking the prim off from the Worn tab then lifts
    /// `@fly` as well, and its item is deleted. The lock is released before
    /// the prim is taken off, and again when a check failed, since the
    /// watchdog would otherwise put it back.
    #[sl_e2e::stage_test]
    fn a_worn_objects_lock_is_held_at_its_point_and_released_with_it() -> Result<(), TestError> {
        stage("rlv_worn_object")
            .needs(Need::LiveGrid(
                "a worn object's script that speaks RLV to its owner (the fake grid runs none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                enable_rlv(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let collar = objects::the_selected_prim(alpha).await?;
                let rezzed = alpha
                    .world()
                    .locator(WorldLocator::full_id(collar))
                    .timeout(WAIT);
                let scripted: Result<String, BodyError> = async {
                    let name = objects::name_it(stage, alpha, &build, COLLAR).await?;
                    objects::write_a_script(alpha, &build, COLLAR_SCRIPT).await?;
                    let editor = objects::the_new_script_editor(alpha);
                    let saved =
                        editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
                    let _compiled = alpha
                        .expect(&saved)
                        .timeout(COMPILED_WITHIN)
                        .to_be_visible()
                        .await?;
                    let _closed = editor.button_key("floater-chrome-close").click().await?;
                    let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                    Ok(name)
                }
                .await;
                let name = match scripted {
                    Ok(name) => name,
                    Err(error) => {
                        // Deleted, so that nothing is left standing for the
                        // next run.
                        alpha.press("Escape").await?;
                        alpha.press("Escape").await?;
                        alpha.press("Ctrl+B").await?;
                        let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;
                        objects::pie(alpha, &rezzed, &objects::DELETE).await?;
                        return Err(error);
                    }
                };
                let node = wear::wear_by_its_pie(alpha, &build, collar, wear::ON_THE_SKULL).await?;
                // The collar's full id, renewed if the watchdog's wear from
                // inventory gave it a new one.
                let mut current = collar;
                let worn: Result<(), BodyError> = async {
                    if node.attachment_point != Some(wear::SKULL) {
                        return Err(format!(
                            "the collar was worn on point {:?}, not the skull",
                            node.attachment_point
                        )
                        .into());
                    }
                    with_restrictions(alpha, 2, 1, async |alpha: &Viewer| {
                        let rows = held_on_the_skull(alpha, BEHAVIOURS, collar);
                        let _detach = alpha
                            .expect(&rows.clone().nth(0))
                            .timeout(WAIT)
                            .to_be_visible()
                            .await?;
                        let behaviours = alpha.ui().window(BEHAVIOURS);
                        for held in ["detach", "fly"] {
                            let _listed = alpha
                                .expect(
                                    &behaviours
                                        .get(Locator::role(Role::ListItem).name_containing(held)),
                                )
                                .to_contain_text(&format!("{collar} (skull)"))
                                .await?;
                        }
                        Ok(())
                    })
                    .await?;
                    with_locks(alpha, 1, async |alpha: &Viewer| {
                        let _locked = alpha
                            .expect(&held_on_the_skull(alpha, LOCKS, collar))
                            .to_contain_text("Attachment")
                            .await?;
                        Ok(())
                    })
                    .await?;

                    // Locked: the Worn tab's Detach is greyed, and a detach
                    // the script makes anyway is undone.
                    wear::detach_is_greyed_on_the_worn_tab(alpha, &name).await?;
                    let already: Vec<Uuid> = on_the_skull(alpha)
                        .await?
                        .into_iter()
                        .filter(|&id| id != collar)
                        .collect();
                    say_on(alpha, COLLAR_CHANNEL, DROP).await?;
                    collar_heard(alpha, DROP).await?;
                    current = put_back_on(alpha, collar, &already).await?;
                    tracing::info!(%current, "the watchdog put the collar back");
                    let back = current;
                    with_locks(alpha, 1, async |alpha: &Viewer| {
                        let _locked = alpha
                            .expect(&held_on_the_skull(alpha, LOCKS, back))
                            .timeout(WAIT)
                            .to_contain_text("Attachment")
                            .await?;
                        Ok(())
                    })
                    .await?;

                    say_on(alpha, COLLAR_CHANNEL, UNLOCK).await?;
                    collar_heard(alpha, UNLOCK).await?;
                    with_locks(alpha, 0, async |_alpha: &Viewer| Ok(())).await?;
                    with_restrictions(alpha, 1, 1, async |alpha: &Viewer| {
                        let _fly = alpha
                            .expect(&held_on_the_skull(alpha, BEHAVIOURS, back))
                            .to_contain_text("fly")
                            .await?;
                        Ok(())
                    })
                    .await
                }
                .await;

                // Released and taken off however the checks went, so that
                // nothing is left worn for the next run.
                let taken_off: Result<(), BodyError> = async {
                    for floater in [BEHAVIOURS, LOCKS] {
                        if alpha.ui().window(floater).is_visible().await? {
                            close_window(alpha, floater).await?;
                        }
                    }
                    if worn.is_err() {
                        // Heard and answered before Detach is asked for: until
                        // the lock is gone the Worn tab refuses it.
                        say_on(alpha, COLLAR_CHANNEL, UNLOCK).await?;
                        collar_heard(alpha, UNLOCK).await?;
                        with_locks(alpha, 0, async |_alpha: &Viewer| Ok(())).await?;
                    }
                    wear::take_off_from_the_worn_tab(stage, alpha, &name, current).await
                }
                .await;
                match (worn, taken_off) {
                    (Err(checks), Err(cleanup)) => {
                        return Err(format!(
                            "{checks}; and taking the collar off failed as well: {cleanup}"
                        )
                        .into());
                    }
                    (Err(checks), Ok(())) => return Err(checks),
                    (Ok(()), taken_off) => taken_off?,
                }

                with_restrictions(alpha, 0, 0, async |alpha: &Viewer| {
                    let _gone = alpha
                        .expect(&held_on_the_skull(alpha, BEHAVIOURS, current))
                        .to_be_detached()
                        .await?;
                    Ok(())
                })
                .await
            })?;
        Ok(())
    }

    // ---- An object's folder given into #RLV, live --------------------------

    /// The name of the prim that gives a folder into `#RLV`.
    const GIVER: &str = "Gives Into RLV";

    /// The channel the giver hears its owner on.
    const GIVE_CHANNEL: i32 = 7359;

    /// What the owner says on [`GIVE_CHANNEL`] to have the giver give.
    const GIVE: &str = "give";

    /// The channel the console's `@getinv` asks its answer on, which nothing
    /// listens to.
    const GETINV_CHANNEL: i32 = 7361;

    /// The folder the giver's gift is filed as, under the shared root.
    const GIFT: &str = "~e2egift";

    /// The shared root's name.
    const SHARED_ROOT: &str = "#RLV";

    /// The giver's script, one line. It listens to its owner on
    /// [`GIVE_CHANNEL`] and on 7360; on hearing [`GIVE`] it subscribes to
    /// the viewer's inventory-offer notices on 7360, so it says back what the
    /// viewer reports there, and gives itself to its owner as the folder
    /// `#RLV/~e2egift`. It says back to its owner whatever it hears, after
    /// [`HEARD`].
    const GIVER_SCRIPT: &str = "default { state_entry() { \
        llListen(7359, \"\", llGetOwner(), \"\"); llListen(7360, \"\", llGetOwner(), \"\"); } \
        listen(integer channel, string name, key id, string said) { \
        if (channel == 7359 && said == \"give\") { llOwnerSay(\"@notify:7360;inv_offer=add\"); \
        llGiveInventoryList(llGetOwner(), \"#RLV/~e2egift\", [llGetScriptName()]); } \
        llOwnerSay(\"RV|\" + said); } }";

    /// The one offer card on screen.
    fn offer_card(alpha: &Viewer) -> UiLocator {
        alpha.ui().test_id("offer-invite-card")
    }

    /// The inventory's rows named `name` directly under the root, the level
    /// below the root's own.
    async fn under_the_root(inventory: &UiLocator, name: &str) -> Result<usize, BodyError> {
        Ok(inventory
            .get(Locator::role(Role::TreeItem).named(name))
            .nodes()
            .await?
            .into_iter()
            .filter(|row| row.level == Some(2))
            .count())
    }

    /// Make the shared root, `#RLV`, under the inventory's root unless it is
    /// there: through the root row's New Folder and the inline rename it
    /// starts. A give into `#RLV` is only one where the folder exists. It is
    /// left for the next run, an empty folder in the test account.
    async fn ensure_the_shared_root(alpha: &Viewer) -> Result<(), BodyError> {
        let inventory = crate::estate_owner::test::inventory(alpha, SHARED_ROOT).await?;
        let started = tokio::time::Instant::now();
        // The skeleton loads after login; give the search a moment to find it.
        while started.elapsed() < Duration::from_secs(5) {
            if under_the_root(&inventory, SHARED_ROOT).await? > 0 {
                return close_inventory(alpha, &inventory).await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _cleared = search.fill("").await?;
        let root = inventory
            .get(Locator::role(Role::TreeItem).named("My Inventory"))
            .nth(0)
            .timeout(WAIT);
        let _menu = root.right_click().await?;
        let _new = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-new-folder"))
            .timeout(WAIT)
            .click()
            .await?;
        let field = inventory.test_id("inventory-rename:field").timeout(WAIT);
        let _shown = alpha.expect(&field).timeout(WAIT).to_be_visible().await?;
        let _named = field.fill(SHARED_ROOT).await?;
        field.press("Enter").await?;
        let _searched = search.fill(SHARED_ROOT).await?;
        let made = tokio::time::timeout(WAIT, async {
            while under_the_root(&inventory, SHARED_ROOT).await.unwrap_or(0) == 0 {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        if made.is_err() {
            return Err("the shared root #RLV was not made under My Inventory".into());
        }
        close_inventory(alpha, &inventory).await
    }

    /// Clear the inventory's search, give the keyboard back to the world and
    /// close the window.
    async fn close_inventory(alpha: &Viewer, inventory: &UiLocator) -> Result<(), BodyError> {
        let _cleared = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill("")
            .await?;
        alpha.press("Escape").await?;
        let _closed = inventory.button_key("floater-chrome-close").click().await?;
        let _hidden = alpha.expect(inventory).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// Ask the console `@getinv` until its answer lists [`GIFT`]: the folder
    /// the viewer filed is one the shared tree, and so a script, sees.
    async fn gift_is_shared(alpha: &Viewer) -> Result<(), BodyError> {
        // Only the answer names the gift: the typed line and its report do
        // not.
        let answered = alpha
            .ui()
            .window(CONSOLE)
            .get(Locator::test_id("rlv-console-line").name_containing(GIFT));
        let started = tokio::time::Instant::now();
        loop {
            run(alpha, &format!("@getinv={GETINV_CHANNEL}")).await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            if answered.count().await? > 0 {
                return Ok(());
            }
            if started.elapsed() >= ANSWERED_WITHIN {
                return Err(format!(
                    "@getinv never listed {GIFT} within {ANSWERED_WITHIN:?}: the gift was not \
                     filed under #RLV"
                )
                .into());
            }
        }
    }

    /// Whether the viewer's inventory holds [`GIFT`] under the shared root.
    async fn gift_filed(alpha: &Viewer) -> Result<bool, BodyError> {
        match alpha
            .inventory(InventoryRoot::Agent, &[SHARED_ROOT, GIFT])
            .await
        {
            Ok(folder) => Ok(folder.is_some()),
            // The path ends at a folder the viewer does not hold: no gift.
            Err(error)
                if matches!(
                    error.automation_error(),
                    Some(AutomationError::InventoryFolderNotFound { .. })
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Which of the rows named [`GIFT`] (counting from 0, in tree order) sits
    /// under the shared root rather than, say, in the Trash: the rows come in
    /// tree order, so it is the one whose nearest folder above it at the
    /// root's children's level is `#RLV`.
    async fn gift_row_under_the_root(inventory: &UiLocator) -> Result<Option<u32>, BodyError> {
        let mut under = None;
        let mut nth: u32 = 0;
        for row in inventory.get(Locator::role(Role::TreeItem)).nodes().await? {
            if row.level == Some(2) {
                under = row.name.clone();
            }
            if row.name.as_deref() == Some(GIFT) {
                if row.level == Some(3) && under.as_deref() == Some(SHARED_ROOT) {
                    return Ok(Some(nth));
                }
                nth = nth.saturating_add(1);
            }
        }
        Ok(None)
    }

    /// Delete the folder [`GIFT`] under the shared root, until the viewer's
    /// inventory holds none there.
    async fn delete_the_gift(alpha: &Viewer) -> Result<(), BodyError> {
        let inventory = crate::estate_owner::test::inventory(alpha, GIFT).await?;
        let gifts = inventory.get(Locator::role(Role::TreeItem).named(GIFT));
        for _gift in 0..5 {
            if !gift_filed(alpha).await? {
                return close_inventory(alpha, &inventory).await;
            }
            let Some(nth) = gift_row_under_the_root(&inventory).await? else {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            };
            let _menu = gifts.clone().nth(nth).timeout(WAIT).right_click().await?;
            let _deleted = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-delete"))
                .timeout(WAIT)
                .click()
                .await?;
            let started = tokio::time::Instant::now();
            while gift_filed(alpha).await? && started.elapsed() < WAIT {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        if gift_filed(alpha).await? {
            return Err(format!("the {GIFT} folder stayed under #RLV").into());
        }
        close_inventory(alpha, &inventory).await
    }

    /// **An object's folder given into `#RLV`, live**
    /// ([[viewer-rlv-enforce-forced-actions]]): with RLV on and the shared
    /// root there, a rezzed prim's script gives itself to its owner as the
    /// folder `#RLV/~e2egift` (`SL_E2E_GRID=opensim|aditi`; the fake grid
    /// runs no script the viewer writes). The offer is not accepted on its
    /// own: its card is accepted, the viewer moves the folder the grid made
    /// into `#RLV` as `~e2egift`, and the console's `@getinv`, run as the
    /// agent and answered from the shared tree, lists it. On Second Life,
    /// whose offer carries the object's SLurl, the script's `@notify`
    /// subscription hears `accepted_in_rlv inv_offer ~e2egift`; OpenSim's
    /// carries none, and the reference tells nobody there. The prim and the
    /// gift are deleted however the checks went.
    #[sl_e2e::stage_test]
    fn an_objects_folder_given_into_rlv_is_filed_there() -> Result<(), TestError> {
        stage("rlv_give_to_rlv")
            .needs(Need::LiveGrid(
                "a script that gives a folder to its owner (the fake grid runs none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                enable_rlv(alpha).await?;
                ensure_the_shared_root(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let giver = objects::the_selected_prim(alpha).await?;
                let prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(giver))
                    .timeout(WAIT);
                let gave: Result<(), BodyError> = async {
                    let _name = objects::name_it(stage, alpha, &build, GIVER).await?;
                    objects::write_a_script(alpha, &build, GIVER_SCRIPT).await?;
                    let editor = objects::the_new_script_editor(alpha);
                    let saved =
                        editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
                    let _compiled = alpha
                        .expect(&saved)
                        .timeout(COMPILED_WITHIN)
                        .to_be_visible()
                        .await?;
                    let _closed = editor.button_key("floater-chrome-close").click().await?;
                    let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                    alpha.press("Escape").await?;
                    alpha.press("Escape").await?;
                    alpha.press("Ctrl+B").await?;
                    let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;

                    say_on(alpha, GIVE_CHANNEL, GIVE).await?;
                    collar_heard(alpha, GIVE).await?;
                    // Held back for the user, as the reference holds a give
                    // into #RLV back from auto-accept.
                    let card = offer_card(alpha);
                    let _shown = alpha.expect(&card).timeout(WAIT).to_be_visible().await?;
                    let _accepted = card.test_id("offer-invite-action:Accept").click().await?;
                    let _answered = alpha.expect(&card).timeout(WAIT).to_be_detached().await?;

                    open_console(alpha).await?;
                    let shared = gift_is_shared(alpha).await;
                    close_window(alpha, CONSOLE).await?;
                    shared?;
                    if stage.on_grid() == sl_e2e::Grid::Aditi {
                        collar_heard(alpha, &format!("/accepted_in_rlv inv_offer {GIFT}")).await?;
                    }
                    Ok(())
                }
                .await;

                // Deleted however the checks went, so that nothing is left
                // standing, or filed, for the next run.
                if alpha.ui().window(CONSOLE).is_visible().await? {
                    close_window(alpha, CONSOLE).await?;
                }
                if build.is_visible().await? {
                    alpha.press("Escape").await?;
                    alpha.press("Escape").await?;
                    alpha.press("Ctrl+B").await?;
                }
                objects::pie(alpha, &prim, &objects::DELETE).await?;
                let _deleted = alpha
                    .expect_world(&prim)
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                let cleaned = delete_the_gift(alpha).await;
                gave?;
                cleaned
            })?;
        Ok(())
    }

    // ---- What the grid sends, under a held restriction --------------------

    /// What the user calls the local blocked-IM string in the receive stage.
    const EDITED_BLOCKED_IM: &str = "*** Not reading IMs right now";

    /// A one-viewer stage for `name` whose grid the test speaks for.
    fn grid_stage(name: &str) -> StageBuilder {
        stage(name).needs(Need::GridControl)
    }

    /// Turn RLV on and type `line` into the console, which holds it until
    /// the console closes.
    async fn hold(alpha: &Viewer, line: &str) -> Result<(), BodyError> {
        enable_rlv(alpha).await?;
        open_console(alpha).await?;
        run(alpha, line).await?;
        expect_line(alpha, &format!("> {line}")).await
    }

    /// **Chat and IMs under `@recvchat` and `@recvim`**: a stranger's nearby
    /// line reaches the transcript as the ellipsis; a stranger's IM shows the
    /// local blocked-IM string, in the wording the user gave it in the
    /// Strings window, and the stranger is told with the remote one as an
    /// auto-response.
    #[sl_e2e::stage_test]
    fn chat_and_ims_are_censored_while_rlv_holds_them() -> Result<(), TestError> {
        grid_stage("rlv_receive_chat_im").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            enable_rlv(alpha).await?;
            open_rlva_window(alpha, &["menu-bar-rlva", "menu-bar-strings"], STRINGS).await?;
            let _typed = alpha
                .ui()
                .window(STRINGS)
                .test_id("rlv-strings-value:field")
                .fill(EDITED_BLOCKED_IM)
                .await?;
            close_window(alpha, STRINGS).await?;
            open_console(alpha).await?;
            run(alpha, "@recvchat=n,recvim=n").await?;
            expect_line(alpha, "INFO: @recvim=n").await?;

            let stranger = AgentKey::from(Uuid::from_u128(two_avatars::STRANGER));
            let agent = stage.agent("Alpha").await?;
            let mut heard = agent.events();
            let now = agent.now();
            agent
                .with_sim(|sim| {
                    sim.send_chat_from_simulator(
                        two_avatars::STRANGER_NAME,
                        ChatSource::Agent(stranger),
                        stranger.uuid(),
                        ChatType::Normal,
                        1,
                        Vector {
                            x: 128.0,
                            y: 129.0,
                            z: 25.0,
                        },
                        "hello there",
                        now,
                    )
                })
                .await
                .map_err(|error| format!("the stranger's chat: {error}"))?;
            let _censored = alpha
                .expect_state(Probe::Conversations)
                .timeout(WAIT)
                .to_include(json!([{
                    "conversation": { "kind": "nearby" },
                    "lines": [{ "speaker": two_avatars::STRANGER_NAME, "text": "..." }],
                }]))
                .await?;

            two_avatars::deliver(
                stage,
                "Alpha",
                &two_avatars::im_from(
                    stage,
                    "Alpha",
                    stranger,
                    two_avatars::STRANGER_NAME,
                    "can you read this?",
                )?,
            )
            .await?;
            let reply = two_avatars::grid_hears(&mut heard, "blocked-IM reply", |event| {
                two_avatars::busy_reply_to(event, stranger).is_some()
            })
            .await?;
            assert_eq!(
                two_avatars::busy_reply_to(&reply, stranger).as_deref(),
                Some(
                    "The Resident you messaged is currently prevented from reading your \
                     instant messages at the moment, please try again later."
                ),
                "the stranger is told with the remote string"
            );
            let _shown = alpha
                .expect_state(Probe::Conversations)
                .timeout(WAIT)
                .to_include(json!([{
                    "conversation": { "kind": "direct", "id": stranger.uuid() },
                    "lines": [{ "text": EDITED_BLOCKED_IM }],
                }]))
                .await?;
            Ok(())
        })?;
        Ok(())
    }

    /// **Teleport offers under `@tplure` and `@accepttp`**: a refused offer
    /// raises no card and the offerer is told why; an offer accepted unasked
    /// goes straight to the grid as the lure's teleport.
    #[sl_e2e::stage_test]
    fn teleport_offers_are_refused_and_accepted_as_rlv_holds() -> Result<(), TestError> {
        grid_stage("rlv_receive_teleport").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            hold(alpha, "@tplure=n").await?;
            let stranger = AgentKey::from(Uuid::from_u128(two_avatars::STRANGER));
            let mut heard = stage.agent("Alpha").await?.events();
            let offer = |id: u128| {
                two_avatars::lure_from_stranger(
                    stage,
                    "Alpha",
                    ImDialog::LureUser,
                    Uuid::from_u128(id),
                    b"",
                )
            };

            two_avatars::deliver(stage, "Alpha", &offer(0x71_0001)?).await?;
            let reply = two_avatars::grid_hears(&mut heard, "refused-offer reply", |event| {
                two_avatars::busy_reply_to(event, stranger).is_some()
            })
            .await?;
            assert_eq!(
                two_avatars::busy_reply_to(&reply, stranger).as_deref(),
                Some("The Resident is currently prevented from accepting. Please try again later."),
                "the offerer is told with the remote string"
            );
            assert_eq!(
                two_avatars::offer_card(alpha).count().await?,
                0,
                "a refused offer raises no card"
            );

            run(alpha, "@tplure=y,accepttp=add").await?;
            expect_line(alpha, "INFO: @accepttp=add").await?;
            let accepted = Uuid::from_u128(0x71_0002);
            two_avatars::deliver(stage, "Alpha", &offer(0x71_0002)?).await?;
            let _teleported = two_avatars::grid_hears(&mut heard, "accepted lure", |event| {
                matches!(event, ServerEvent::TeleportViaLure { lure_id, .. }
                        if lure_id.get() == accepted)
            })
            .await?;
            Ok(())
        })?;
        Ok(())
    }

    /// The conference the invitation stage is asked into.
    const CONFERENCE: u128 = 0xC0F_0001;

    /// **A conference invitation under `@recvim`**: the conference opens, but
    /// the line its invitation carries is shown as the local blocked-IM
    /// string.
    #[sl_e2e::stage_test]
    fn a_conference_invitation_is_censored_while_recvim_is_held() -> Result<(), TestError> {
        grid_stage("rlv_receive_conference").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            hold(alpha, "@recvim=n").await?;
            let host = AgentKey::from(Uuid::from_u128(two_avatars::STRANGER));
            let own = stage.agent_id("Alpha")?;
            let session = ImSessionId::from(Uuid::from_u128(CONFERENCE));
            stage
                .grid()?
                .open_conference(session, "Planning", host, &[own]);
            stage
                .agent("Alpha")
                .await?
                .with_sim(|sim| {
                    sim.enqueue_chatterbox_invitation(&Event::ConferenceInvited {
                        session_id: session.get(),
                        from_agent_id: host,
                        from_name: two_avatars::STRANGER_NAME.to_owned(),
                        dialog: ImDialog::SessionConferenceStart,
                        session: ChatSessionKind::Conference { id: session },
                        session_name: "Planning".to_owned(),
                        message: "Join us?".to_owned(),
                        channel: InviteChannel::Text,
                        region_id: Uuid::nil(),
                        position: RegionCoordinates::new(0.0, 0.0, 0.0),
                        parent_estate_id: 1,
                        timestamp: None,
                        binary_bucket: Vec::new(),
                    });
                })
                .await;
            let _censored = alpha
                .expect_state(Probe::Conversations)
                .timeout(WAIT)
                .to_include(json!([{
                    "conversation": { "kind": "conference", "id": session.get() },
                    "lines": [{ "text": "*** IM blocked by your viewer" }],
                }]))
                .await?;
            Ok(())
        })?;
        Ok(())
    }

    /// **`@acceptpermission` on somebody else's object**: a question from a
    /// catalogue prim (the catalogue owner's) for taking controls is granted
    /// unasked, and because the object is not the user's own, nearby chat says
    /// so.
    #[sl_e2e::stage_test]
    fn acceptpermission_grants_unasked_and_tells_nearby_chat() -> Result<(), TestError> {
        let catalogue = sl_fake_grid::fixtures::scenarios::scenario("catalogue")
            .ok_or("the catalogue scenario is not registered")?
            .dress(sl_fake_grid::RegionConfig::default());
        grid_stage("rlv_receive_acceptpermission")
            .region(catalogue)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let prim = sl_fake_grid::fixtures::catalogue::entry("plain-box")
                    .ok_or("the catalogue has no plain box")?;
                let _seen = alpha
                    .expect_world(
                        &alpha
                            .world()
                            .locator(WorldLocator::full_id(prim.full_id.uuid())),
                    )
                    .timeout(WAIT)
                    .to_be_attached()
                    .await?;
                hold(alpha, "@acceptpermission=add").await?;
                let item = InventoryKey::from(Uuid::from_u128(0x9E53_0004));
                let agent = stage.agent("Alpha").await?;
                let now = agent.now();
                let question = ScriptPermissionRequest {
                    task_id: prim.full_id,
                    item_id: item,
                    object_name: "Controller".to_owned(),
                    object_owner: "Catalogue Owner".to_owned(),
                    experience_id: None,
                    permissions: ScriptPermissions(ScriptPermissions::TAKE_CONTROLS),
                };
                agent
                    .with_sim(|sim| sim.send_script_question(&question, now))
                    .await
                    .map_err(|error| format!("asking the question: {error}"))?;
                let answer = script_answer(stage, prim.full_id, item).await?;
                assert_eq!(
                    answer,
                    ScriptPermissions(ScriptPermissions::TAKE_CONTROLS),
                    "taking controls is granted unasked"
                );
                let _told = alpha
                    .expect_state(Probe::Conversations)
                    .timeout(WAIT)
                    .to_include(json!([{
                        "conversation": { "kind": "nearby" },
                        "lines": [{ "text": "has been granted permission to" }],
                    }]))
                    .await?;
                let _listed = alpha
                    .expect_state(Probe::Conversations)
                    .timeout(WAIT)
                    .to_include(json!([{
                        "conversation": { "kind": "nearby" },
                        "lines": [{ "text": "Act on your control inputs" }],
                    }]))
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The answer the grid has from the viewer for the script `item` in
    /// `task`, once it has one.
    async fn script_answer(
        stage: &Stage,
        task: ObjectKey,
        item: InventoryKey,
    ) -> Result<ScriptPermissions, BodyError> {
        let agent = stage.agent("Alpha").await?;
        let started = std::time::Instant::now();
        loop {
            if let Some(answer) = agent.with_sim(|sim| sim.script_grant(task, item)).await {
                return Ok(answer);
            }
            if started.elapsed() >= WAIT {
                return Err("the grid never had an answer from the viewer".into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The scripted object whose permission question the stage puts.
    const ASKING_TASK: u128 = 0x9E53_0B1F;

    /// **A script's permissions under `@tploc`**: a question for
    /// `PERMISSION_TELEPORT` alone is answered at once with nothing granted,
    /// raises no card, and the user is told the object was refused.
    #[sl_e2e::stage_test]
    fn a_teleport_permission_is_refused_while_tploc_is_held() -> Result<(), TestError> {
        grid_stage("rlv_receive_permission").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            hold(alpha, "@tploc=n").await?;
            let task = ObjectKey::from(Uuid::from_u128(ASKING_TASK));
            let item = InventoryKey::from(Uuid::from_u128(0x9E53_0003));
            let owner = stage.account_name("Alpha")?.to_owned();
            let agent = stage.agent("Alpha").await?;
            let now = agent.now();
            let question = ScriptPermissionRequest {
                task_id: task,
                item_id: item,
                object_name: "Teleporter".to_owned(),
                object_owner: owner,
                experience_id: None,
                permissions: ScriptPermissions(ScriptPermissions::TELEPORT),
            };
            agent
                .with_sim(|sim| sim.send_script_question(&question, now))
                .await
                .map_err(|error| format!("asking the question: {error}"))?;
            let _told = alpha
                .expect_notification()
                .timeout(WAIT)
                .to_show("RLVaBlockedPermissionTeleport")
                .await?;
            let answer = script_answer(stage, task, item).await?;
            assert_eq!(answer, ScriptPermissions(0), "nothing is granted");
            assert_eq!(
                alpha
                    .ui()
                    .test_id("script-permission-action:Yes")
                    .count()
                    .await?,
                0,
                "no card is raised"
            );
            Ok(())
        })?;
        Ok(())
    }
}
