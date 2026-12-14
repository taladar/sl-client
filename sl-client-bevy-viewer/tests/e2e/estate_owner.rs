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
//!   back to the sender, who is in the region, as a system message.
//!
//! Each runs on the fake grid, whose estate owner the viewer is, and on the
//! local OpenSim (`SL_E2E_GRID=opensim`, nextest's `live-opensim` profile,
//! which hands it the `estate-owner` avatar). A window opened again asks the
//! grid afresh, so what it reads is what the grid kept. Only the viewer's own
//! state is read, so both grids are held to the same thing. The OpenSim run
//! leaves the estate's flags and lists as it found them.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::{Locator, Probe, Role};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_proto::Uuid;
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
    async fn region_id(alpha: &Viewer) -> Result<Uuid, BodyError> {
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
    async fn open_tab(alpha: &Viewer, region: Uuid, tab: &str) -> Result<UiLocator, BodyError> {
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
    async fn close_window(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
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
        let picker = alpha.ui().window(&format!(
            "avatar-picker#about-region/{region}/{}",
            list.picker
        ));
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
        let _listed = alpha
            .expect(&row(window, list, name))
            .timeout(WAIT)
            .to_be_visible()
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

    /// **The access lists, on the local OpenSim.** Beta is the grid god,
    /// which nextest's `live-opensim` profile claims beside the estate owner:
    /// no other test claims it, and its key sorts after the estate owner's,
    /// so Alpha stays the owner.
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
