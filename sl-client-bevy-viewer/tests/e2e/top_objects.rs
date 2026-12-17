//! End-to-end tests for the estate's Top Objects windows on a live grid
//! ([[test-e2e-live-opensim-top-objects]]): the region's report of what
//! costs it the most script time (Top Scripts) and the most collisions (Top
//! Colliders), asked for from About Region's Debug tab with a
//! `LandStatRequest` and answered over the event queue.
//!
//! The estate owner rezzes a prim whose script keeps busy on a timer and a
//! physical prim that spins on the ground. Each report lists its prim among
//! the region's; a row picked shows the object's id; a filter by the prim's
//! name narrows the report to it; and Return Selected sends it back to its
//! owner (`ParcelReturnObjects` over the whole region naming the object),
//! so it leaves the world, drops out of the report and is filed in the
//! owner's inventory. Disable Selected (`ParcelDisableObjects`) is sent too,
//! and OpenSim, which has no handler for it, leaves the script running.
//!
//! Only on the local OpenSim (`SL_E2E_GRID=opensim`, nextest's
//! `live-opensim` profile, which hands it the `estate-owner` avatar): the
//! report needs estate powers, which no aditi test avatar has, and a grid
//! that runs scripts and physics, which the fake grid does not.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role, WorldLocator};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_proto::Uuid;
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::estate_owner::test as estate;
    use crate::objects::test as objects;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// How long a report is asked for again until it lists a prim: a
    /// script's time is summed over a window of the simulator's, and a
    /// physical prim's collisions over the last physics step, so a prim can
    /// be missing from a report asked for too soon.
    const LISTED_WITHIN: Duration = Duration::from_secs(90);

    /// How long a refreshed report waits before it is asked again.
    const REASK: Duration = Duration::from_secs(3);

    /// The name of the prim whose script keeps busy (with the run's stamp).
    const BUSY: &str = "Top Scripts Busy";

    /// The name of the physical prim that spins on the ground.
    const SPINNER: &str = "Top Colliders Spin";

    /// The busy prim's script, one line, as the editor is typed into key by
    /// key: five times a second it reads its position a few hundred times,
    /// which is script time every report of the region's counts.
    const BUSY_SCRIPT: &str = "default { state_entry() { llSetTimerEvent(0.2); } \
        timer() { integer i; for (i = 0; i < 300; ++i) { llGetPos(); } } }";

    /// The spinning prim's script: it makes the prim physical and turns it
    /// about its vertical axis with a lasting torque, so that it stays awake
    /// and touches the ground in every physics step. OpenSim's collider
    /// report (ubODE's `GetTopColliders`) lists only bodies that are awake,
    /// scored by their contacts in the last step, so a prim at rest, asleep,
    /// is not on it. The torque is set again every second: ubODE drops one
    /// set while the prim is selected, as it is in the Build window when the
    /// script starts, and friction would stop a spin given once.
    const SPINNER_SCRIPT: &str = "default { state_entry() { \
        llSetStatus(STATUS_PHYSICS, TRUE); llSetTimerEvent(1.0); } \
        timer() { llSetTorque(<0.0, 0.0, llGetMass() * 3.0>, TRUE); } }";

    /// One of the two reports, and the About Region button that asks for it.
    #[derive(Debug, Clone, Copy)]
    struct Report {
        /// The window kind, as its id and its table's element begin.
        window: &'static str,
        /// The Debug tab's button that opens it.
        button: &'static str,
    }

    /// The top scripts.
    const TOP_SCRIPTS: Report = Report {
        window: "top-scripts",
        button: "about-region-top-scripts",
    };

    /// The top colliders.
    const TOP_COLLIDERS: Report = Report {
        window: "top-colliders",
        button: "about-region-top-colliders",
    };

    /// A one-viewer stage on the local OpenSim, as its estate owner.
    fn live(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "scripts, physics and a report of them (the fake grid has none)",
            ))
            .needs(Need::OpenSim("the estate owner's login"))
    }

    /// With the Build window open on a prim just rezzed: name it, write
    /// `script` into it, wait for the save to compile it and close the
    /// editor, leaving the Build window open. Returns the prim's name.
    async fn script_it(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        label: &str,
        script: &str,
    ) -> Result<String, BodyError> {
        let name = objects::name_it(stage, alpha, build, label).await?;
        objects::write_a_script(alpha, build, script).await?;
        let editor = objects::the_new_script_editor(alpha);
        let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
        let _compiled = alpha
            .expect(&saved)
            .timeout(COMPILED_WITHIN)
            .to_be_visible()
            .await?;
        let _closed = editor.button_key("floater-chrome-close").click().await?;
        let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
        Ok(name)
    }

    /// Open the report `report` on `region` from About Region's Debug tab,
    /// and close About Region, leaving the report's window.
    async fn open_report(
        alpha: &Viewer,
        region: Uuid,
        report: Report,
    ) -> Result<UiLocator, BodyError> {
        let about = estate::open_tab(alpha, region, "about-region-tab-debug").await?;
        let _asked = about
            .test_id(&format!("about-region-button:{}", report.button))
            .timeout(WAIT)
            .click()
            .await?;
        let window = alpha.ui().window(&format!("{}#{region}", report.window));
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        estate::close_window(alpha, &about).await?;
        Ok(window)
    }

    /// The names of the rows the report shows. The table keeps a pool of
    /// row nodes and parks the ones it does not need, nameless, so only the
    /// named ones are rows of the report.
    async fn listed(window: &UiLocator, report: Report) -> Result<Vec<String>, BodyError> {
        let nodes = window
            .test_id(&format!("{}:table", report.window))
            .get(Locator::role(Role::ListItem))
            .nodes()
            .await?;
        Ok(nodes
            .into_iter()
            .filter_map(|node| node.name)
            .filter(|name| !name.trim().is_empty())
            .collect())
    }

    /// The report's row naming `name`.
    fn row(window: &UiLocator, report: Report, name: &str) -> UiLocator {
        window
            .test_id(&format!("{}:table", report.window))
            .get(Locator::role(Role::ListItem).name_containing(name))
    }

    /// One of the window's buttons, by its caption's key.
    fn button(window: &UiLocator, key: &str) -> UiLocator {
        window.test_id(&format!("top-objects-button:{key}"))
    }

    /// Refresh the report until it lists `name`, as a report asked for before
    /// the region has counted the prim does not.
    async fn until_listed(
        alpha: &Viewer,
        window: &UiLocator,
        report: Report,
        name: &str,
    ) -> Result<(), BodyError> {
        let ours = row(window, report, name);
        let found = tokio::time::timeout(LISTED_WITHIN, async {
            loop {
                if ours.count().await? > 0 {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(REASK).await;
                let _refreshed = button(window, "top-objects-refresh").click().await?;
            }
        })
        .await;
        match found {
            Ok(result) => result?,
            Err(_elapsed) => {
                let names = listed(window, report).await?;
                return Err(format!(
                    "the {} report never listed {name:?}; it listed {names:?}",
                    report.window
                )
                .into());
            }
        }
        let _shown = alpha.expect(&ours).timeout(WAIT).to_be_visible().await?;
        Ok(())
    }

    /// Pick the row naming `name` and check that the window shows the
    /// object's id `id` under the list.
    async fn pick(
        alpha: &Viewer,
        window: &UiLocator,
        report: Report,
        name: &str,
        id: Uuid,
    ) -> Result<(), BodyError> {
        let _picked = row(window, report, name).click().await?;
        let shown = window.get(Locator::role(Role::Text).name_containing(id.to_string()));
        let _id = alpha.expect(&shown).timeout(WAIT).to_be_visible().await?;
        Ok(())
    }

    /// Filter the report by the object name `name` and check that it then
    /// lists that one row and no other.
    async fn filter_to(window: &UiLocator, report: Report, name: &str) -> Result<(), BodyError> {
        let field = window.test_id("top-objects-object-field:field");
        let _typed = field.fill(name).await?;
        // The object row's Filter is the first of the three.
        let _asked = button(window, "top-objects-filter").nth(0).click().await?;
        let narrowed = tokio::time::timeout(WAIT, async {
            loop {
                if let [only] = listed(window, report).await?.as_slice()
                    && only.contains(name)
                {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match narrowed {
            Ok(result) => result,
            Err(_elapsed) => {
                let names = listed(window, report).await?;
                Err(format!(
                    "the {} report filtered by {name:?} listed {names:?}",
                    report.window
                )
                .into())
            }
        }
    }

    /// Return the picked object with Return Selected: it leaves the world,
    /// the refreshed report no longer lists it, and its owner's inventory
    /// window finds it, filed.
    async fn return_selected(
        alpha: &Viewer,
        window: &UiLocator,
        report: Report,
        name: &str,
        prim: &WorldHandle,
    ) -> Result<(), BodyError> {
        let _returned = button(window, "top-objects-return-selected")
            .click()
            .await?;
        let _gone = alpha
            .expect_world(prim)
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        let _refreshed = button(window, "top-objects-refresh").click().await?;
        let _unlisted = alpha
            .expect(&row(window, report, name))
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        let inventory = estate::inventory(alpha, name).await?;
        let _filed = alpha
            .expect(&estate::item_row(&inventory, name))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        estate::close_window(alpha, &inventory).await
    }

    /// Disable the picked object with Disable Selected. OpenSim has no
    /// handler for `ParcelDisableObjects`, so its script keeps running: the
    /// report, asked again a few times, still lists it.
    async fn disable_is_ignored(
        window: &UiLocator,
        report: Report,
        name: &str,
    ) -> Result<(), BodyError> {
        let _disabled = button(window, "top-objects-disable-selected")
            .click()
            .await?;
        for _ask in 0..3 {
            tokio::time::sleep(REASK).await;
            let _refreshed = button(window, "top-objects-refresh").click().await?;
        }
        tokio::time::sleep(REASK).await;
        if row(window, report, name).count().await? == 0 {
            return Err(format!(
                "the {} report no longer lists {name:?} after Disable Selected, \
                 which OpenSim does not handle",
                report.window
            )
            .into());
        }
        Ok(())
    }

    /// Delete the prim `prim`, if it still stands, from its pie.
    async fn delete_if_standing(alpha: &Viewer, prim: &WorldHandle) -> Result<(), BodyError> {
        if alpha
            .expect_world(prim)
            .timeout(Duration::from_secs(1))
            .to_be_attached()
            .await
            .is_err()
        {
            return Ok(());
        }
        objects::pie(alpha, prim, &objects::DELETE).await?;
        let _deleted = alpha
            .expect_world(prim)
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// The checks, on the two prims rezzed: each report lists its prim,
    /// picks it, narrows to it by name and returns it; the scripts report
    /// first tries Disable Selected.
    async fn the_reports_find_and_return_them(
        alpha: &Viewer,
        region: Uuid,
        busy: (&str, Uuid, &WorldHandle),
        spinner: (&str, Uuid, &WorldHandle),
    ) -> Result<(), BodyError> {
        let (busy_name, busy_id, busy_prim) = busy;
        let scripts = open_report(alpha, region, TOP_SCRIPTS).await?;
        until_listed(alpha, &scripts, TOP_SCRIPTS, busy_name).await?;
        pick(alpha, &scripts, TOP_SCRIPTS, busy_name, busy_id).await?;
        filter_to(&scripts, TOP_SCRIPTS, busy_name).await?;
        pick(alpha, &scripts, TOP_SCRIPTS, busy_name, busy_id).await?;
        disable_is_ignored(&scripts, TOP_SCRIPTS, busy_name).await?;
        pick(alpha, &scripts, TOP_SCRIPTS, busy_name, busy_id).await?;
        return_selected(alpha, &scripts, TOP_SCRIPTS, busy_name, busy_prim).await?;
        estate::close_window(alpha, &scripts).await?;

        let (spinner_name, spinner_id, spinner_prim) = spinner;
        let colliders = open_report(alpha, region, TOP_COLLIDERS).await?;
        until_listed(alpha, &colliders, TOP_COLLIDERS, spinner_name).await?;
        pick(alpha, &colliders, TOP_COLLIDERS, spinner_name, spinner_id).await?;
        filter_to(&colliders, TOP_COLLIDERS, spinner_name).await?;
        pick(alpha, &colliders, TOP_COLLIDERS, spinner_name, spinner_id).await?;
        return_selected(alpha, &colliders, TOP_COLLIDERS, spinner_name, spinner_prim).await?;
        estate::close_window(alpha, &colliders).await
    }

    /// **Top Scripts and Top Colliders, live**: the estate owner rezzes a
    /// prim whose script keeps busy and a physical prim spinning on the
    /// ground; the scripts report lists the first and the colliders report
    /// the second, a row picked shows its object's id, a filter by the
    /// prim's name narrows the report to it, Disable Selected leaves the
    /// busy script running on OpenSim, and Return Selected takes each prim
    /// out of the world and the report and files it in the owner's
    /// inventory. A prim still standing when a check failed is deleted.
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_finds_and_returns_its_top_scripts_and_colliders() -> Result<(), TestError>
    {
        live("top_objects_live").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            objects::arrived(alpha).await?;
            let region = estate::region_id(alpha).await?;
            let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
            let busy_id = objects::the_selected_prim(alpha).await?;
            let busy_prim = alpha
                .world()
                .locator(WorldLocator::full_id(busy_id))
                .timeout(WAIT);
            let mut spinner_prim = None;
            let checked: Result<(), BodyError> = async {
                let busy_name = script_it(stage, alpha, &build, BUSY, BUSY_SCRIPT).await?;
                let _spot = objects::place_a_prim(stage, alpha, &build, None).await?;
                let spinner_id = objects::the_selected_prim(alpha).await?;
                let handle = alpha
                    .world()
                    .locator(WorldLocator::full_id(spinner_id))
                    .timeout(WAIT);
                spinner_prim = Some(handle.clone());
                let spinner_name = script_it(stage, alpha, &build, SPINNER, SPINNER_SCRIPT).await?;
                alpha.press("Escape").await?;
                alpha.press("Escape").await?;
                alpha.press("Ctrl+B").await?;
                let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;
                the_reports_find_and_return_them(
                    alpha,
                    region,
                    (&busy_name, busy_id, &busy_prim),
                    (&spinner_name, spinner_id, &handle),
                )
                .await
            }
            .await;

            // Deleted however the checks went, so that nothing is left
            // running for the next run.
            if build.is_visible().await? {
                alpha.press("Ctrl+B").await?;
            }
            if let Some(spinner) = &spinner_prim {
                delete_if_standing(alpha, spinner).await?;
            }
            delete_if_standing(alpha, &busy_prim).await?;
            checked
        })?;
        Ok(())
    }
}
