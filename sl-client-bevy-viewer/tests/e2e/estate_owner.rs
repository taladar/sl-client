//! End-to-end tests for what the owner of an estate writes from About
//! Region's Estate and Access tabs, through the automation driver alone
//! ([[test-e2e-live-opensim-estate-tab]]):
//!
//! - the estate's flags: a box ticked or cleared and applied is how the
//!   estate reads when the window is opened again, and the boxes left alone
//!   read as they did;
//! - the access lists: a second avatar, Beta, added to the allowed residents
//!   and the managers through the avatar picker is on both lists when the
//!   window is opened again, and removed from each is gone from it; banned
//!   once logged out, it is on the banned residents, and unbanned, gone; the
//!   owner, added too, is on no list, as the grid never changes a list about
//!   the estate owner;
//! - the messages: a message to the region and one to the estate each come
//!   back to the sender, who is in the region, as a system message;
//! - the kick ([[test-e2e-live-opensim-estate-kick-groups]]): Beta, kicked
//!   from the Estate tab, is told it was kicked out, and exits;
//! - sending home: Beta, sent home from the Region tab, is told a teleport
//!   has started, and lands at home, or with no home to go to is kicked;
//! - the allowed groups: a group of the owner's own, added through the group
//!   picker, is on the list when the window is opened again, and removed, is
//!   not;
//! - the covenant ([[test-e2e-live-opensim-estate-covenant]]): a notecard the
//!   owner makes, writes and saves, dropped on the Covenant tab, is the
//!   covenant the tab reads when the window is opened again, and Reset
//!   leaves the estate with none; the note is deleted afterwards.
//!
//! Each runs on the fake grid, whose estate owner the viewer is, and on the
//! local OpenSim (`SL_E2E_GRID=opensim`, nextest's `live-opensim` profile,
//! which hands it the `estate-owner` avatar). A window opened again asks the
//! grid afresh, so what it reads is what the grid kept. Only the viewer's own
//! state is read, so both grids are held to the same thing. The OpenSim run
//! leaves the estate's flags and lists as it found them.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::{InventoryRoot, Locator, LogStream, Probe, Role};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_fake_grid::GroupConfig;
    use sl_proto::{GroupKey, Uuid};
    use sl_viewer_driver::{UiLocator, Viewer};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How often a wait on the viewer's state looks again.
    const POLL: Duration = Duration::from_millis(500);

    /// The Region / Estate window's menu path.
    const REGION_ESTATE: [&str; 2] = ["menu-bar-world", "menu-bar-region-estate"];

    /// The Estate tab's flag boxes, in the order the tab shows them.
    const FLAGS: [&str; 7] = [
        "about-region-estate-public",
        "about-region-estate-direct-tp",
        "about-region-estate-payment",
        "about-region-estate-age",
        "about-region-estate-bots",
        "about-region-estate-voice",
        "about-region-estate-override",
    ];

    /// The box the flags test flips: voice changes nothing for the other
    /// tests sharing the estate, where public access, direct teleport and
    /// the payment and age gates would change who may come in and where.
    const FLIPPED: &str = "about-region-estate-voice";

    /// The region message the messages test sends.
    const REGION_MESSAGE: &str = "The region test message.";

    /// The estate message the messages test sends.
    const ESTATE_MESSAGE: &str = "The estate test message.";

    /// One of the two lists the access test adds Beta to.
    #[derive(Debug, Clone, Copy)]
    struct List {
        /// The list's name in its test ids (`about-region-allowed`, …).
        table: &'static str,
        /// The key of its Add button's caption.
        add: &'static str,
        /// The field its avatar picker is keyed by.
        picker: &'static str,
    }

    /// The allowed residents.
    const ALLOWED: List = List {
        table: "about-region-allowed",
        add: "about-region-add-allowed",
        picker: "about-region-allowed",
    };

    /// The estate managers.
    const MANAGERS: List = List {
        table: "about-region-managers",
        add: "about-region-add-manager",
        picker: "about-region-manager",
    };

    /// The banned residents.
    const BANNED: List = List {
        table: "about-region-banned",
        add: "about-region-add-banned",
        picker: "about-region-banned",
    };

    /// The id of the region `alpha` stands in, once it stands in one.
    pub(crate) async fn region_id(alpha: &Viewer) -> Result<Uuid, BodyError> {
        let _placed = alpha
            .expect_state(Probe::Agent)
            .at("/position")
            .timeout(WAIT)
            .to_be_present()
            .await?;
        let readout = alpha.agent().await?;
        let region = readout.region.ok_or("Alpha is in no region")?;
        Ok(region.id.ok_or("Alpha's region has no id")?)
    }

    /// Open the Region / Estate window on `region`, on the tab `tab`
    /// (`about-region-tab-estate`, …). A window opened asks the grid afresh.
    pub(crate) async fn open_tab(
        alpha: &Viewer,
        region: Uuid,
        tab: &str,
    ) -> Result<UiLocator, BodyError> {
        let _opened = alpha.menu_path(&REGION_ESTATE).await?;
        let window = alpha.ui().window(&format!("about-region#{region}"));
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key(tab))
            .click()
            .await?;
        Ok(window)
    }

    /// Close `window` with its ✕.
    pub(crate) async fn close_window(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
        let _closed = window.test_id("floater-button:close").click().await?;
        let _gone = alpha.expect(window).to_be_hidden().await?;
        Ok(())
    }

    /// Open the Estate tab and wait until the grid's estate reply has filled
    /// it in: the estate's name shows once it has, and the boxes take the
    /// estate's flags in the same frame.
    async fn estate_tab(alpha: &Viewer, region: Uuid) -> Result<UiLocator, BodyError> {
        let window = open_tab(alpha, region, "about-region-tab-estate").await?;
        let name = window.test_id("about-region-estate-name");
        let found = tokio::time::timeout(WAIT, async {
            loop {
                if name
                    .text()
                    .await?
                    .is_some_and(|text| !text.trim().is_empty())
                {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await;
        match found {
            Ok(result) => result?,
            Err(_elapsed) => return Err("the Estate tab never named its estate".into()),
        }
        Ok(window)
    }

    /// The box `key` of the Estate tab.
    fn flag(window: &UiLocator, key: &str) -> UiLocator {
        window.get(Locator::role(Role::Checkbox).name_key(key))
    }

    /// Whether each of the Estate tab's boxes is ticked, in [`FLAGS`] order.
    async fn flags(window: &UiLocator) -> Result<Vec<bool>, BodyError> {
        let mut ticked = Vec::with_capacity(FLAGS.len());
        for key in FLAGS {
            ticked.push(flag(window, key).is_checked().await?);
        }
        Ok(ticked)
    }

    /// Flip the box [`FLIPPED`], apply, and close the window.
    async fn flip_and_apply(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
        let flipped = flag(window, FLIPPED);
        let _live = alpha.expect(&flipped).timeout(WAIT).to_be_enabled().await?;
        let _clicked = flipped.click().await?;
        let _applied = window
            .test_id("about-region-button:about-region-apply-estate")
            .click()
            .await?;
        close_window(alpha, window).await
    }

    /// `before` with the box [`FLIPPED`] flipped.
    fn with_flipped(before: &[bool]) -> Vec<bool> {
        FLAGS
            .iter()
            .zip(before)
            .map(|(key, ticked)| if *key == FLIPPED { !ticked } else { *ticked })
            .collect()
    }

    /// **The estate's flags**: the voice box flipped and applied reads
    /// flipped when the window is opened again, the other boxes unchanged;
    /// flipped back, the estate reads as it did.
    async fn the_owner_flips_and_restores_an_estate_flag(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let region = region_id(alpha).await?;
        let window = estate_tab(alpha, region).await?;
        let before = flags(&window).await?;
        flip_and_apply(alpha, &window).await?;

        let window = estate_tab(alpha, region).await?;
        assert_eq!(
            flags(&window).await?,
            with_flipped(&before),
            "the estate as the grid kept it after the flip ({FLAGS:?})"
        );
        flip_and_apply(alpha, &window).await?;

        let window = estate_tab(alpha, region).await?;
        assert_eq!(
            flags(&window).await?,
            before,
            "the estate as the grid kept it after the flip back ({FLAGS:?})"
        );
        close_window(alpha, &window).await
    }

    /// The row of `list` that names `name`.
    fn row(window: &UiLocator, list: List, name: &str) -> UiLocator {
        window
            .test_id(&format!("{}:table", list.table))
            .get(Locator::role(Role::ListItem).name_containing(name))
    }

    /// Add `agent` to `list` through the avatar picker, by its key, and wait
    /// until its row shows.
    async fn add(
        alpha: &Viewer,
        window: &UiLocator,
        region: Uuid,
        list: List,
        agent: Uuid,
        name: &str,
    ) -> Result<(), BodyError> {
        let _asked = window
            .test_id(&format!("about-region-button:{}", list.add))
            .click()
            .await?;
        pick_avatar(alpha, region, list.picker, agent).await?;
        let _listed = alpha
            .expect(&row(window, list, name))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// Pick `agent`, by its key, in the avatar picker the window on `region`
    /// opened for its field `field`, and confirm it.
    async fn pick_avatar(
        alpha: &Viewer,
        region: Uuid,
        field: &str,
        agent: Uuid,
    ) -> Result<(), BodyError> {
        let picker = alpha
            .ui()
            .window(&format!("avatar-picker#about-region/{region}/{field}"));
        let _shown = alpha.expect(&picker).timeout(WAIT).to_be_visible().await?;
        // A pasted key is looked up by id, which the grid answers without a
        // name search.
        let _typed = picker
            .test_id("avatar-picker-search:field")
            .fill(&agent.to_string())
            .await?;
        let _go = picker
            .test_id("avatar-picker:avatar-picker-go")
            .click()
            .await?;
        let _row = picker
            .test_id("avatar-picker-row")
            .timeout(WAIT)
            .click()
            .await?;
        let _ok = picker
            .test_id("avatar-picker:avatar-picker-ok")
            .click()
            .await?;
        Ok(())
    }

    /// Remove the row of `list` that names `name`, and wait until it goes.
    async fn remove(
        alpha: &Viewer,
        window: &UiLocator,
        list: List,
        name: &str,
    ) -> Result<(), BodyError> {
        let listed = row(window, list, name);
        let _removed = listed
            .test_id("about-region-button:remove-access")
            .timeout(WAIT)
            .click()
            .await?;
        let _gone = alpha.expect(&listed).timeout(WAIT).to_be_detached().await?;
        Ok(())
    }

    /// Open the Access tab afresh and wait until the allowed list has come:
    /// until it names `listed`.
    async fn access_tab_listing(
        alpha: &Viewer,
        region: Uuid,
        listed: &str,
    ) -> Result<UiLocator, BodyError> {
        let window = open_tab(alpha, region, "about-region-tab-access").await?;
        let _allowed = alpha
            .expect(&row(&window, ALLOWED, listed))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(window)
    }

    /// **The access lists**: Beta added to the allowed residents and the
    /// managers is on both when the window is opened again; removed from the
    /// managers, it is on the allowed residents alone; removed from those and
    /// logged out, then banned, it is on the banned residents alone; and
    /// unbanned, it is on no list. The owner, added to the allowed residents
    /// first, is on no list: the grid never changes a list about the estate
    /// owner, and says nothing.
    ///
    /// A list the window has not been sent yet reads empty, so each "not on
    /// it" is read once a list sent after it has come: the allowed residents
    /// follow the managers, and the banned residents follow both. The last
    /// read has no such list and waits only for the estate's own reply, which
    /// the lists follow.
    async fn the_owner_adds_and_removes_a_resident_on_the_access_lists(
        stage: &Stage,
    ) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let owner = stage.account_name("Alpha")?.to_owned();
        let me = stage.agent_id("Alpha")?.uuid();
        // Beta's id is read once its viewer is in the world.
        let _arrived = region_id(&stage.viewer("Beta")?).await?;
        let beta = stage.agent_id("Beta")?.uuid();
        let name = stage.account_name("Beta")?.to_owned();
        let region = region_id(alpha).await?;

        let window = open_tab(alpha, region, "about-region-tab-access").await?;
        add(alpha, &window, region, ALLOWED, me, &owner).await?;
        add(alpha, &window, region, ALLOWED, beta, &name).await?;
        add(alpha, &window, region, MANAGERS, beta, &name).await?;
        close_window(alpha, &window).await?;

        let window = access_tab_listing(alpha, region, &name).await?;
        let _not_the_owner = alpha
            .expect(&row(&window, ALLOWED, &owner))
            .to_be_detached()
            .await?;
        let _manager = alpha
            .expect(&row(&window, MANAGERS, &name))
            .to_be_visible()
            .await?;
        remove(alpha, &window, MANAGERS, &name).await?;
        close_window(alpha, &window).await?;

        let window = access_tab_listing(alpha, region, &name).await?;
        let _no_manager = alpha
            .expect(&row(&window, MANAGERS, &name))
            .to_be_detached()
            .await?;
        remove(alpha, &window, ALLOWED, &name).await?;

        // The ban, of Beta logged out: a ban sends a resident in the region
        // home, or logs it out where it has no home to go to.
        stage.log_out_viewer("Beta").await?;
        add(alpha, &window, region, BANNED, beta, &name).await?;
        close_window(alpha, &window).await?;

        // The banned residents come after the allowed ones.
        let window = open_tab(alpha, region, "about-region-tab-access").await?;
        let _banned = alpha
            .expect(&row(&window, BANNED, &name))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        let _not_allowed = alpha
            .expect(&row(&window, ALLOWED, &name))
            .to_be_detached()
            .await?;
        remove(alpha, &window, BANNED, &name).await?;
        close_window(alpha, &window).await?;

        let window = estate_tab(alpha, region).await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-access"))
            .click()
            .await?;
        let _not_banned = alpha
            .expect(&row(&window, BANNED, &name))
            .to_be_detached()
            .await?;
        close_window(alpha, &window).await
    }

    /// **The messages**: a message to the region, through the Region tab's
    /// prompt, and one to the estate, typed into the Estate tab, each come
    /// back to the sender as a system message.
    async fn the_owner_messages_the_region_and_the_estate(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let region = region_id(alpha).await?;

        let window = open_tab(alpha, region, "about-region-tab-region").await?;
        let asked = window.test_id("about-region-button:about-region-message-region");
        let _live = alpha.expect(&asked).timeout(WAIT).to_be_enabled().await?;
        let _asked = asked.click().await?;
        let _prompt = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show("MessageRegion")
            .await?;
        let _typed = alpha
            .ui()
            .test_id("toast-input:field")
            .fill(REGION_MESSAGE)
            .await?;
        let _ok = alpha.ui().test_id("toast-button:OK").click().await?;
        let _told = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_contain(REGION_MESSAGE)
            .await?;

        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-estate"))
            .click()
            .await?;
        let _typed = window
            .get(Locator::role(Role::Textbox).name_key("about-region-estate-message"))
            .fill(ESTATE_MESSAGE)
            .await?;
        let send = window.test_id("about-region-button:about-region-send-estate-message");
        let _live = alpha.expect(&send).timeout(WAIT).to_be_enabled().await?;
        let _sent = send.click().await?;
        let _told = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_contain(ESTATE_MESSAGE)
            .await?;
        close_window(alpha, &window).await
    }

    /// What the grid kicks an avatar the estate owner kicks with, on both
    /// grids (OpenSim's `EstateModule`).
    const KICKED_OUT: &str = "You have been kicked out";

    /// What OpenSim kicks an avatar it was asked to send home with, where
    /// that avatar has no home to go to (`EstateModule`).
    const HOME_FAILED: &str = "You were teleported home by the region owner, but the TP failed";

    /// What became of Beta once Alpha acted on it, as Beta's own viewer heard
    /// it.
    #[derive(Debug)]
    enum Fate {
        /// Kicked off the grid: the `Kicked` entry as the viewer printed it,
        /// the grid's reason in it.
        Kicked(String),
        /// Teleported: within the region (`TeleportLocal`) or to another
        /// (`TeleportFinished`), by its entry's kind.
        Teleported(String),
    }

    /// Run `act`, and read Beta's events from before it on until Beta is
    /// kicked or teleported. The log is streamed rather than waited on: a
    /// kicked viewer exits, and what it recorded before is on its way by
    /// then. Returns the fate, and the kinds of the teleport entries that came
    /// before it (`TeleportStarted`, `TeleportFailed`, …).
    async fn beta_after(
        beta: &Viewer,
        act: impl Future<Output = Result<(), BodyError>>,
    ) -> Result<(Fate, Vec<String>), BodyError> {
        let mut stream = beta.subscribe(&[LogStream::Event]).await?;
        act.await?;
        let read = tokio::time::timeout(WAIT, async {
            let mut before = Vec::new();
            while let Some(page) = stream.next().await {
                for entry in page.entries {
                    match entry.kind.as_str() {
                        "Kicked" => return Ok((Fate::Kicked(entry.detail), before)),
                        "TeleportLocal" | "TeleportFinished" => {
                            return Ok((Fate::Teleported(entry.kind), before));
                        }
                        kind if kind.starts_with("Teleport") => before.push(entry.kind),
                        _other => {}
                    }
                }
            }
            Err::<_, BodyError>(
                format!("Beta's viewer went away neither kicked nor teleported (heard {before:?})")
                    .into(),
            )
        })
        .await;
        match read {
            Ok(fate) => fate,
            Err(_elapsed) => Err("Beta was neither kicked nor teleported".into()),
        }
    }

    /// **The kick**: Alpha kicks Beta from the Estate tab, through the avatar
    /// picker, and Beta's viewer is told it was kicked out, and shows it on
    /// the disconnect screen in the grid's words. The teardown quits it.
    async fn the_owner_kicks_a_resident(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let beta_viewer = stage.viewer("Beta")?;
        let _arrived = region_id(&beta_viewer).await?;
        let beta = stage.agent_id("Beta")?.uuid();
        let region = region_id(alpha).await?;
        let window = estate_tab(alpha, region).await?;
        let kick = window.test_id("about-region-button:about-region-kick-estate");
        let _live = alpha.expect(&kick).timeout(WAIT).to_be_enabled().await?;

        let (fate, _teleport) = beta_after(&beta_viewer, async {
            let _asked = kick.click().await?;
            pick_avatar(alpha, region, "about-region-kick", beta).await
        })
        .await?;
        match fate {
            Fate::Kicked(detail) if detail.contains(KICKED_OUT) => {}
            other => return Err(format!("Beta was to be kicked out, and was {other:?}").into()),
        }
        let _told = beta_viewer
            .expect_notification()
            .timeout(WAIT)
            .to_contain(KICKED_OUT)
            .await?;
        close_window(alpha, &window).await
    }

    /// **Sending home**: Alpha sends Beta home from the Region tab, through
    /// the avatar picker. Beta's viewer is told a teleport has started, and
    /// then either lands at home or, where it has no home, is told the
    /// teleport failed and is kicked with OpenSim's words for it.
    ///
    /// Which is the grid's and the account's: the fake grid sends an avatar
    /// that never set a home to its start region's centre, so Beta lands, in
    /// the region it stands in; OpenSim refuses an account with no home
    /// ("Home set not"), and the grid god it hands the live stage as Beta has
    /// none (`book/src/gridspec/estate.md`). On the fake grid it has to land.
    async fn the_owner_sends_a_resident_home(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let beta_viewer = stage.viewer("Beta")?;
        let _arrived = region_id(&beta_viewer).await?;
        let beta = stage.agent_id("Beta")?.uuid();
        let region = region_id(alpha).await?;
        let window = open_tab(alpha, region, "about-region-tab-region").await?;
        let home = window.test_id("about-region-button:about-region-teleport-home-one");
        let _live = alpha.expect(&home).timeout(WAIT).to_be_enabled().await?;

        let (fate, teleport) = beta_after(&beta_viewer, async {
            let _asked = home.click().await?;
            pick_avatar(alpha, region, "about-region-teleport", beta).await
        })
        .await?;
        if !teleport.iter().any(|kind| kind == "TeleportStarted") {
            return Err(format!("Beta was not told a teleport started ({teleport:?})").into());
        }
        match fate {
            // Landed at home, in this region or another.
            Fate::Teleported(_kind) => {}
            Fate::Kicked(detail) if stage.grid().is_err() && detail.contains(HOME_FAILED) => {
                // Gone, as the grid does with an avatar with no home; the
                // viewer shows the disconnect until the teardown quits it.
                if !teleport.iter().any(|kind| kind == "TeleportFailed") {
                    return Err(format!(
                        "Beta was kicked for a failed teleport home it was not told of \
                         ({teleport:?})"
                    )
                    .into());
                }
            }
            other => {
                return Err(format!("Beta was to be sent home, and was {other:?}").into());
            }
        }
        close_window(alpha, &window).await
    }

    /// The allowed groups, by the name of its test ids.
    const GROUPS: List = List {
        table: "about-region-allowed-groups",
        add: "about-region-add-allowed-group",
        picker: "about-region-allowed-group",
    };

    /// **The allowed groups**: a group of Alpha's own, added through the group
    /// picker, is on the allowed groups when the window is opened again, and
    /// removed, is not.
    ///
    /// The group is the first the picker lists of Alpha's: on the fake grid
    /// the one the stage founds for it, on OpenSim one the estate owner is a
    /// member of. The groups list comes before the banned residents, which may
    /// well be empty, so the last read waits only for the estate's own reply,
    /// which the lists follow.
    async fn the_owner_allows_and_removes_a_group(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let region = region_id(alpha).await?;

        let window = open_tab(alpha, region, "about-region-tab-access").await?;
        let _asked = window
            .test_id(&format!("about-region-button:{}", GROUPS.add))
            .click()
            .await?;
        let picker = alpha.ui().window(&format!(
            "group-picker#about-region/{region}/{}",
            GROUPS.picker
        ));
        let _shown = alpha.expect(&picker).timeout(WAIT).to_be_visible().await?;
        let first = picker.test_id("group-picker-row:0");
        let _listed = alpha.expect(&first).timeout(WAIT).to_be_visible().await?;
        let name = first
            .text()
            .await?
            .filter(|name| !name.trim().is_empty())
            .ok_or("the estate owner is in no group the picker names")?;
        let _picked = first.click().await?;
        let _ok = picker
            .test_id("group-picker:group-picker-ok")
            .click()
            .await?;
        let _added = alpha
            .expect(&row(&window, GROUPS, &name))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        close_window(alpha, &window).await?;

        let window = open_tab(alpha, region, "about-region-tab-access").await?;
        let _kept = alpha
            .expect(&row(&window, GROUPS, &name))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        remove(alpha, &window, GROUPS, &name).await?;
        close_window(alpha, &window).await?;

        let window = estate_tab(alpha, region).await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-access"))
            .click()
            .await?;
        let _gone = alpha
            .expect(&row(&window, GROUPS, &name))
            .to_be_detached()
            .await?;
        close_window(alpha, &window).await
    }

    /// The name the inventory gives a new notecard ("New Notecard").
    const NOTE: &str = "New Note";

    /// The covenant the covenant test writes into its notecard.
    const COVENANT_TEXT: &str = "The estate test covenant: keep the lawns tidy.";

    /// What the Covenant tab shows for an estate with no covenant.
    const NO_COVENANT: &str = "There is no Covenant provided for this Estate.";

    /// The most notecard rows [`clear_notes`] takes away.
    const NOTE_SWEEP: usize = 8;

    /// The ids of the notecards named [`NOTE`] the viewer lists in the
    /// top-level folder `folder`, once it has the folder's contents.
    async fn notes_in(alpha: &Viewer, folder: &str) -> Result<Vec<Uuid>, BodyError> {
        let path = [folder];
        let loaded = tokio::time::timeout(WAIT, async {
            loop {
                match alpha.inventory(InventoryRoot::Agent, &path).await {
                    Ok(Some(listed)) if listed.loaded => return Ok(listed),
                    Ok(_unloaded) => tokio::time::sleep(POLL).await,
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .map_err(|_elapsed| format!("the viewer never had the {folder} folder's contents"))??;
        Ok(loaded
            .items
            .into_iter()
            .filter(|item| item.kind == "notecard" && item.name == NOTE)
            .map(|item| item.id)
            .collect())
    }

    /// How many [`NOTE`] notecards the Notecards folder and the Trash hold.
    async fn note_rows(alpha: &Viewer) -> Result<(usize, usize), BodyError> {
        Ok((
            notes_in(alpha, "Notecards").await?.len(),
            notes_in(alpha, "Trash").await?.len(),
        ))
    }

    /// The inventory window, opened afresh — so it stands over any window
    /// opened before it, such as About Region — and searched for `term`. It
    /// opens from the toolbar button rather than Ctrl+I, which a focused text
    /// field keeps.
    pub(crate) async fn inventory(alpha: &Viewer, term: &str) -> Result<UiLocator, BodyError> {
        let inventory = alpha.ui().window("inventory");
        if inventory.is_visible().await? {
            close_window(alpha, &inventory).await?;
        }
        let _clicked = alpha
            .ui()
            .test_id("bottom-toolbar-button:toggle-inventory")
            .click()
            .await?;
        let _shown = alpha.expect(&inventory).to_be_visible().await?;
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(term)
            .await?;
        Ok(inventory)
    }

    /// The inventory row naming the item `name`.
    pub(crate) fn item_row(inventory: &UiLocator, name: &str) -> UiLocator {
        inventory
            .get(Locator::role(Role::TreeItem).named(name))
            .timeout(WAIT)
    }

    /// Take every [`NOTE`] notecard away for good — to the Trash, then out of
    /// it — through the inventory window `inventory`, already narrowed to
    /// [`NOTE`]. On the live grid these are the stage's own leftovers, from a
    /// run that stopped before its cleanup: the estate owner is a test avatar
    /// of the account pool, and a second note would make the row the stage
    /// drags ambiguous.
    async fn clear_notes(alpha: &Viewer, inventory: &UiLocator) -> Result<(), BodyError> {
        for _step in 0..NOTE_SWEEP {
            let was = note_rows(alpha).await?;
            if was == (0, 0) {
                return Ok(());
            }
            let _menu = item_row(inventory, NOTE).nth(0).right_click().await?;
            // A row in the Trash offers Purge, any other Delete; the menu
            // holds only the entry it offers.
            let purge = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-purge-item"));
            let delete = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-delete"));
            let entry = tokio::time::timeout(WAIT, async {
                loop {
                    if purge.count().await.unwrap_or(0) > 0 {
                        return purge.clone();
                    }
                    if delete.count().await.unwrap_or(0) > 0 {
                        return delete.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_elapsed| "the note's menu offered neither Delete nor Purge")?;
            let _picked = entry.click().await?;
            let changed = tokio::time::timeout(WAIT, async {
                while note_rows(alpha).await.is_ok_and(|now| now == was) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            if changed.is_err() {
                return Err(format!(
                    "a note row stayed where it was ({was:?} in Notecards and the Trash)"
                )
                .into());
            }
        }
        Err(format!("more than {NOTE_SWEEP} note rows to clear").into())
    }

    /// Make a new notecard in the Notecards folder, through the folder row's
    /// New Notecard, write [`COVENANT_TEXT`] into it and save it. Returns the
    /// note's item id.
    async fn write_note(alpha: &Viewer) -> Result<Uuid, BodyError> {
        let inventory = inventory(alpha, NOTE).await?;
        clear_notes(alpha, &inventory).await?;

        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill("Notecards")
            .await?;
        let _menu = item_row(&inventory, "Notecards")
            .nth(0)
            .right_click()
            .await?;
        let _picked = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-new-notecard"))
            .timeout(WAIT)
            .click()
            .await?;
        let made = tokio::time::timeout(WAIT, async {
            loop {
                let notes = notes_in(alpha, "Notecards").await?;
                if let Some(id) = notes.first() {
                    return Ok::<Uuid, BodyError>(*id);
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await;
        let note = match made {
            Ok(result) => result?,
            Err(_elapsed) => return Err(format!("no {NOTE:?} came to the Notecards folder").into()),
        };

        // Opened, written and saved.
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(NOTE)
            .await?;
        let _menu = item_row(&inventory, NOTE).right_click().await?;
        let _opened = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-open"))
            .click()
            .await?;
        let editor = alpha.ui().window(&format!("notecard-editor#{note}"));
        let body = editor.test_id("notecard-body:field");
        let _shown = alpha.expect(&body).timeout(WAIT).to_be_visible().await?;
        let _typed = body.fill(COVENANT_TEXT).await?;
        let _saved = editor
            .get(Locator::role(Role::Button).name_key("notecard-save"))
            .click()
            .await?;
        let _done = alpha
            .expect(&editor.get(Locator::default().name_key("notecard-status-saved")))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        close_window(alpha, &editor).await?;
        close_window(alpha, &inventory).await?;
        Ok(note)
    }

    /// Wait for the modal notice `template`, then dismiss it with its OK — a
    /// modal alert refuses every other click while it is up.
    async fn acknowledge(alpha: &Viewer, template: &str) -> Result<(), BodyError> {
        let _notice = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show(template)
            .await?;
        let ok = alpha.ui().test_id("toast-button:OK");
        let _ok = ok.click().await?;
        let _gone = alpha.expect(&ok).to_be_detached().await?;
        Ok(())
    }

    /// Open the Covenant tab afresh and wait until its body reads `text`: the
    /// covenant the grid has, read over the estate's own transfer.
    async fn covenant_reads(
        alpha: &Viewer,
        region: Uuid,
        text: &str,
    ) -> Result<UiLocator, BodyError> {
        let window = open_tab(alpha, region, "about-region-tab-covenant").await?;
        let _read = alpha
            .expect(&window.test_id("about-region-covenant-body"))
            .timeout(WAIT)
            .to_contain_text(text)
            .await?;
        Ok(window)
    }

    /// **The covenant**: a notecard the owner makes, writes and saves,
    /// dropped on the Covenant tab and confirmed, is the covenant the tab
    /// reads, also when the window is opened again; Reset, confirmed, leaves
    /// the estate with none, again also on a fresh open. The note is deleted
    /// afterwards, also after a failed check, and the covenant reset.
    ///
    /// The live run starts from no covenant (OpenSim keeps it per region, and
    /// the local grid's regions have none) and leaves none.
    async fn the_owner_sets_and_resets_the_covenant(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let region = region_id(alpha).await?;
        let note = write_note(alpha).await?;
        let checked = set_and_reset_the_covenant(alpha, region).await;
        // The note goes whatever the checks found; a covenant left set by a
        // failed check is reset here too.
        let cleaned = async {
            let inventory = self::inventory(alpha, NOTE).await?;
            clear_notes(alpha, &inventory).await?;
            close_window(alpha, &inventory).await?;
            if checked.is_err() {
                reset_covenant(alpha, region).await?;
            }
            Ok::<(), BodyError>(())
        }
        .await;
        match (checked, cleaned) {
            (Ok(()), Ok(())) => Ok(()),
            (Ok(()), Err(cleanup)) => {
                Err(format!("cleaning up after the covenant of note {note}: {cleanup}").into())
            }
            (Err(error), Ok(())) => Err(format!("the covenant of note {note}: {error}").into()),
            (Err(error), Err(cleanup)) => Err(format!(
                "the covenant of note {note}: {error} (and cleaning up after it: {cleanup})"
            )
            .into()),
        }
    }

    /// Reset the covenant from a fresh Covenant tab, if the tab reads one.
    async fn reset_covenant(alpha: &Viewer, region: Uuid) -> Result<(), BodyError> {
        let window = open_tab(alpha, region, "about-region-tab-covenant").await?;
        let reset = window.test_id("about-region-button:about-region-reset-covenant");
        let _live = alpha.expect(&reset).timeout(WAIT).to_be_enabled().await?;
        let _reset = reset.click().await?;
        acknowledge(alpha, "EstateChangeCovenant").await?;
        let _none = alpha
            .expect(&window.test_id("about-region-covenant-body"))
            .timeout(WAIT)
            .to_contain_text(NO_COVENANT)
            .await?;
        close_window(alpha, &window).await
    }

    /// The checks of [`the_owner_sets_and_resets_the_covenant`], once the note
    /// is written. The inventory opens after the window it drags onto, so it
    /// stands over it.
    async fn set_and_reset_the_covenant(alpha: &Viewer, region: Uuid) -> Result<(), BodyError> {
        let window = open_tab(alpha, region, "about-region-tab-covenant").await?;
        let panel = window.test_id("about-region-tabs:panel:4");
        let inventory = &inventory(alpha, NOTE).await?;
        let row = item_row(inventory, NOTE);
        let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
        let _dropped = row.drag_to(&panel).await?;
        acknowledge(alpha, "EstateChangeCovenant").await?;
        let _shown = alpha
            .expect(&window.test_id("about-region-covenant-body"))
            .timeout(WAIT)
            .to_contain_text(COVENANT_TEXT)
            .await?;
        close_window(alpha, &window).await?;
        // The inventory stands over the tab; Reset is under it.
        close_window(alpha, inventory).await?;

        let window = covenant_reads(alpha, region, COVENANT_TEXT).await?;
        close_window(alpha, &window).await?;
        reset_covenant(alpha, region).await?;
        let window = covenant_reads(alpha, region, NO_COVENANT).await?;
        close_window(alpha, &window).await
    }

    /// The group the fake grid founds for Alpha, for the allowed groups.
    const STAGE_GROUP: u128 = 0x57A6_E6A0_0001;

    /// The fake-grid stage: Alpha is the grid's estate owner.
    fn fake(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            // The first estate manager is the grid's estate owner.
            .estate_manager("Alpha")
    }

    /// The live stage: the local OpenSim, whose estate the `estate-owner`
    /// avatar nextest's `live-opensim` profile claims owns.
    fn live(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("an estate the avatar owns"))
            .needs(Need::OpenSim("the estate owner's login"))
    }

    /// **The estate's flags, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_flips_and_restores_an_estate_flag() -> Result<(), TestError> {
        fake("estate_owner_flags").run(the_owner_flips_and_restores_an_estate_flag)?;
        Ok(())
    }

    /// **The estate's flags, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_flips_and_restores_an_estate_flag() -> Result<(), TestError> {
        live("estate_owner_flags_live").run(the_owner_flips_and_restores_an_estate_flag)?;
        Ok(())
    }

    /// **The access lists, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_adds_and_removes_a_resident_on_the_access_lists() -> Result<(), TestError> {
        fake("estate_owner_access")
            .viewer("Beta")
            .run(the_owner_adds_and_removes_a_resident_on_the_access_lists)?;
        Ok(())
    }

    /// **The access lists, on the local OpenSim.** Beta is the
    /// resident that owns nothing, which nextest's `live-opensim` profile
    /// claims beside the estate owner: OpenSim refuses to ban an
    /// administrator. Its key sorts after the estate owner's, so Alpha stays
    /// the owner.
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_adds_and_removes_a_resident_on_the_access_lists() -> Result<(), TestError>
    {
        live("estate_owner_access_live")
            .viewer("Beta")
            .run(the_owner_adds_and_removes_a_resident_on_the_access_lists)?;
        Ok(())
    }

    /// **The messages, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_messages_the_region_and_the_estate() -> Result<(), TestError> {
        fake("estate_owner_messages").run(the_owner_messages_the_region_and_the_estate)?;
        Ok(())
    }

    /// **The messages, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_messages_the_region_and_the_estate() -> Result<(), TestError> {
        live("estate_owner_messages_live").run(the_owner_messages_the_region_and_the_estate)?;
        Ok(())
    }

    /// **The kick, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_kicks_a_resident() -> Result<(), TestError> {
        fake("estate_owner_kick")
            .viewer("Beta")
            .run(the_owner_kicks_a_resident)?;
        Ok(())
    }

    /// **The kick, on the local OpenSim**, of the grid god as Beta, which few
    /// other tests claim.
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_kicks_a_resident() -> Result<(), TestError> {
        live("estate_owner_kick_live")
            .viewer("Beta")
            .run(the_owner_kicks_a_resident)?;
        Ok(())
    }

    /// **Sending home, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_sends_a_resident_home() -> Result<(), TestError> {
        fake("estate_owner_home")
            .viewer("Beta")
            .run(the_owner_sends_a_resident_home)?;
        Ok(())
    }

    /// **Sending home, on the local OpenSim**, of the grid god as Beta.
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_sends_a_resident_home() -> Result<(), TestError> {
        live("estate_owner_home_live")
            .viewer("Beta")
            .run(the_owner_sends_a_resident_home)?;
        Ok(())
    }

    /// **The allowed groups, on the fake grid**, where Alpha founded a group.
    #[sl_e2e::stage_test]
    fn the_estate_owner_allows_and_removes_a_group() -> Result<(), TestError> {
        fake("estate_owner_groups")
            .configure_grid(|grid| {
                grid.group(GroupConfig {
                    group_id: GroupKey::from(Uuid::from_u128(STAGE_GROUP)),
                    name: "Estate Test Group".to_owned(),
                    charter: String::new(),
                    founder: (sl_e2e::FIRST_NAME.to_owned(), "Alpha".to_owned()),
                    members: Vec::new(),
                })
            })
            .run(the_owner_allows_and_removes_a_group)?;
        Ok(())
    }

    /// **The allowed groups, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_allows_and_removes_a_group() -> Result<(), TestError> {
        live("estate_owner_groups_live").run(the_owner_allows_and_removes_a_group)?;
        Ok(())
    }

    /// **The covenant, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_sets_and_resets_the_covenant() -> Result<(), TestError> {
        fake("estate_owner_covenant").run(the_owner_sets_and_resets_the_covenant)?;
        Ok(())
    }

    /// **The covenant, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_sets_and_resets_the_covenant() -> Result<(), TestError> {
        live("estate_owner_covenant_live").run(the_owner_sets_and_resets_the_covenant)?;
        Ok(())
    }

    /// Flipping the voice box leaves every other box as it was.
    #[test]
    fn only_the_voice_box_is_flipped() {
        let before = [true, true, false, false, false, true, false];
        assert_eq!(
            with_flipped(&before),
            vec![true, true, false, false, false, false, false]
        );
    }
}
