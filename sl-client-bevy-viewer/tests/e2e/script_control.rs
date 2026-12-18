//! End-to-end tests for a task script's run controls in the script editor
//! ([[test-e2e-live-script-control]], [[api-g9]]'s `SetScriptRunning` and
//! `ScriptReset`): the **Running** toggle stops and starts the script at once,
//! and **Reset** starts it over, as the reference's live script editor does.
//!
//! The script counts up in its prim's floating text twice a second, so what
//! the grid did is read off the prim: a stopped script's count stands still,
//! a started one's climbs again, and a reset one's starts over from one. On
//! the fake grid the script is a fixture box's, opened from the Build
//! window's Content tab; on a live grid it is written into a freshly rezzed
//! prim, as the fake grid runs no script written in the viewer.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role, WorldLocator};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_fake_grid::world::{TaskInventory, box_prim, region_wide_parcel};
    use sl_fake_grid::{RegionConfig, RegionFixture};
    use sl_proto::{
        AgentKey, AssetKey, InventoryKey, ObjectKey, OwnerKey, ParcelKey, RegionLocalObjectId,
        RegionLocalParcelId, TaskInventoryItem, Uuid, Vector,
    };
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long a change may take to reach the viewer.
    const WAIT: Duration = Duration::from_secs(30);

    /// How long the live script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// The counting script, one line, as the live editor is typed into key
    /// by key: a timer that counts up in the prim's floating text twice a
    /// second.
    const COUNTER: &str = "integer n; default { state_entry() { llSetTimerEvent(0.5); } \
                           timer() { llSetText((string)(++n), <1.0, 1.0, 1.0>, 1.0); } }";

    /// The name the live prim is given (with the run's stamp).
    const COUNTER_NAME: &str = "Counts Up";

    /// How many steps the count must climb to show the script runs.
    const STEPS: u32 = 4;

    /// How long a stopped count is watched for not moving: six of the
    /// script's half-second steps.
    const STANDS_FOR: Duration = Duration::from_secs(3);

    /// How long a stop is given to reach the grid, and the last text the
    /// script set before it to reach the viewer, before the count is watched.
    const STOP_SETTLES: Duration = Duration::from_secs(2);

    /// How high the count climbs before Reset is pressed, so that starting
    /// over is told apart from climbing.
    const RESET_ABOVE: u32 = 8;

    /// The count the prim's floating text shows, once it shows one.
    async fn shown_count(prim: &WorldHandle) -> Result<Option<u32>, BodyError> {
        Ok(prim
            .node()
            .await?
            .hover_text
            .and_then(|text| text.trim().parse().ok()))
    }

    /// Wait until the count reads at least `at_least`; what it read then.
    async fn counts_to(prim: &WorldHandle, at_least: u32) -> Result<u32, BodyError> {
        let mut last = None;
        let reached = tokio::time::timeout(WAIT, async {
            loop {
                if let Some(now) = shown_count(prim).await? {
                    last = Some(now);
                    if now >= at_least {
                        return Ok::<u32, BodyError>(now);
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match reached {
            Ok(reached) => reached,
            Err(_elapsed) => Err(format!(
                "the count reached {last:?}, never {at_least}: the script is not running"
            )
            .into()),
        }
    }

    /// Wait until the count reads below `below`, as it does once the script
    /// starts over; what it read then.
    async fn starts_over(prim: &WorldHandle, below: u32) -> Result<u32, BodyError> {
        let mut last = None;
        let fell = tokio::time::timeout(WAIT, async {
            loop {
                if let Some(now) = shown_count(prim).await? {
                    last = Some(now);
                    if now < below {
                        return Ok::<u32, BodyError>(now);
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match fell {
            Ok(fell) => fell,
            Err(_elapsed) => Err(format!(
                "the count went on from {below} to {last:?}: the script was not reset"
            )
            .into()),
        }
    }

    /// Check that the count stands still for [`STANDS_FOR`]; where it stood.
    async fn stands_still(prim: &WorldHandle) -> Result<u32, BodyError> {
        tokio::time::sleep(STOP_SETTLES).await;
        let stopped = shown_count(prim)
            .await?
            .ok_or("the stopped script's prim shows no count")?;
        tokio::time::sleep(STANDS_FOR).await;
        let later = shown_count(prim)
            .await?
            .ok_or("the stopped script's prim lost its count")?;
        if later != stopped {
            return Err(format!(
                "the count went from {stopped} to {later} with Running unticked: the script \
                 was not stopped"
            )
            .into());
        }
        Ok(stopped)
    }

    /// In the open script `editor` of the counting script on `prim`: untick
    /// Running and see the count stand still, tick it and see the count climb
    /// again, then press Reset and see it start over.
    async fn the_controls_stop_start_and_reset(
        alpha: &Viewer,
        editor: &UiLocator,
        prim: &WorldHandle,
    ) -> Result<(), BodyError> {
        let running = editor.get(Locator::role(Role::Checkbox).name_key("script-running"));
        // Ticked once the grid has answered that the script runs.
        let _answered = alpha.expect(&running).timeout(WAIT).to_be_checked().await?;
        let first = counts_to(prim, 1).await?;
        let _counting = counts_to(prim, first.saturating_add(STEPS)).await?;

        let _unticked = running.click().await?;
        let _stopping = alpha
            .expect(&running)
            .timeout(WAIT)
            .to_be_unchecked()
            .await?;
        let stopped = stands_still(prim).await?;

        let _ticked = running.click().await?;
        let _starting = alpha.expect(&running).timeout(WAIT).to_be_checked().await?;
        let climbed = counts_to(prim, stopped.saturating_add(STEPS)).await?;

        let high = counts_to(prim, climbed.max(RESET_ABOVE)).await?;
        let _reset = editor.button_key("script-reset").click().await?;
        let again = starts_over(prim, high).await?;
        tracing::info!(
            first,
            stopped,
            climbed,
            high,
            again,
            "the count through the controls"
        );
        // Running the whole time: a reset starts the script over, it does
        // not stop it.
        let _counting = counts_to(prim, again.saturating_add(STEPS)).await?;
        let _still = alpha.expect(&running).timeout(WAIT).to_be_checked().await?;
        Ok(())
    }

    /// The fixture box's region-local id.
    const BOX: RegionLocalObjectId = RegionLocalObjectId(0x5C0);

    /// The fixture box's key.
    fn box_key() -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(0x5C05))
    }

    /// The fixture box's script.
    fn script_key() -> InventoryKey {
        InventoryKey::from(Uuid::from_u128(0x5C07))
    }

    /// The fixture box's name.
    const BOX_NAME: &str = "Counter Box";

    /// A region of one public parcel and the box, its counting script
    /// running. The box is given to Alpha once Alpha is in.
    fn region() -> Result<RegionConfig, TestError> {
        let owner = AgentKey::from(Uuid::from_u128(0x5C00));
        let asset = AssetKey::from(Uuid::from_u128(0x5C06));
        let mut fixture = RegionFixture::new();
        fixture.world.add_parcel(
            region_wide_parcel(RegionLocalParcelId(1), OwnerKey::Agent(owner), "Counter"),
            ParcelKey::from(Uuid::from_u128(0x5C0A)),
            0.0,
        );
        let mut counter = box_prim(
            BOX,
            box_key(),
            owner,
            Vector {
                x: 130.0,
                y: 128.0,
                z: 25.5,
            },
            Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        );
        let mut properties = sl_fake_grid::world::default_object_properties(&counter);
        BOX_NAME.clone_into(&mut properties.name);
        counter.properties = Some(properties);
        fixture.world.objects.push(counter);
        let item = TaskInventoryItem {
            item_id: script_key(),
            parent_task: box_key(),
            asset_id: Some(asset),
            name: "Counter".to_owned(),
            ..sl_fake_grid::scenario::stock_script_item()
        };
        let mut contents = TaskInventory::stated(1, vec![item]);
        let _running = contents.running.insert(script_key());
        fixture
            .world
            .add_task_inventory(BOX, contents)
            .map_err(|_contents| "the box is not in the region")?;
        let _previous = fixture.assets.insert(asset, COUNTER.as_bytes().to_vec());
        Ok(fixture.into_region(RegionConfig::default()))
    }

    /// Makes Alpha the owner of the box and its script, and sends the box
    /// again: only who may modify a prim may open its script to edit.
    async fn give_alpha_the_box(stage: &Stage) -> Result<(), BodyError> {
        let owner = OwnerKey::Agent(stage.agent_id("Alpha")?);
        let agent = stage.agent("Alpha").await?;
        let now = agent.now();
        agent
            .with_world(|world, sim| {
                let Some(given) = world.give_object(box_key(), owner) else {
                    return Err("the region has no counter box".to_owned());
                };
                sl_fake_grid::world::send_objects(sim, &[given], now)
                    .map_err(|error| error.to_string())
            })
            .await
            .map_err(|error| format!("giving Alpha the box: {error}"))?;
        Ok(())
    }

    /// Opens the box's script from the Build window's Content tab; its
    /// editor.
    async fn open_the_box_script(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        // The window opens on Create with nothing selected; a click there
        // would rez rather than select.
        let _move = build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        let _selected = alpha
            .world()
            .object_named(BOX_NAME)
            .timeout(WAIT)
            .select()
            .await?;
        let _content = build
            .get(Locator::role(Role::Tab).name_key("build-tab-content"))
            .click()
            .await?;
        let row = build.get(Locator::role(Role::ListItem).name_containing("Counter"));
        let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
        let _opened = row.double_click().await?;
        let editor = alpha.ui().window(&format!(
            "script-editor#{}/{}",
            box_key().uuid(),
            script_key().uuid()
        ));
        let _shown = alpha.expect(&editor).timeout(WAIT).to_be_visible().await?;
        Ok(editor)
    }

    /// **The run controls on the fake grid**: the fixture box's counting
    /// script, opened from the Build window, is stopped and started by its
    /// Running toggle and started over by Reset, as its floating text shows.
    #[sl_e2e::stage_test]
    fn the_script_editor_stops_starts_and_resets_a_fixture_script() -> Result<(), TestError> {
        StageBuilder::new("script_control_fake")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(region()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                give_alpha_the_box(stage).await?;
                let editor = open_the_box_script(alpha).await?;
                let prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(box_key().uuid()))
                    .timeout(WAIT);
                the_controls_stop_start_and_reset(alpha, &editor, &prim).await
            })?;
        Ok(())
    }

    /// With the Build window open on the rezzed prim: name it, write the
    /// counting script and wait for the save to compile it. The editor stays
    /// open.
    async fn make_it_count(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
    ) -> Result<UiLocator, BodyError> {
        let _name = objects::name_it(stage, alpha, build, COUNTER_NAME).await?;
        objects::write_a_script(alpha, build, COUNTER).await?;
        let editor = objects::the_new_script_editor(alpha);
        let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
        let _compiled = alpha
            .expect(&saved)
            .timeout(COMPILED_WITHIN)
            .to_be_visible()
            .await?;
        Ok(editor)
    }

    /// **The run controls on a live grid** (`SL_E2E_GRID=opensim|aditi`; the
    /// fake grid runs no script written in the viewer): a counting script
    /// written into a rezzed prim is stopped and started by the editor's
    /// Running toggle and started over by Reset, as the grid's own floating
    /// text for the prim shows. The prim is deleted also when a check failed.
    #[sl_e2e::stage_test]
    fn a_live_script_editor_stops_starts_and_resets_its_script() -> Result<(), TestError> {
        StageBuilder::new("script_control_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a script written in the viewer (the fake grid runs none)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let counter = objects::the_selected_prim(alpha).await?;
                let prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(counter))
                    .timeout(WAIT);
                let controlled: Result<(), BodyError> = async {
                    let editor = make_it_count(stage, alpha, &build).await?;
                    the_controls_stop_start_and_reset(alpha, &editor, &prim).await?;
                    let _closed = editor.button_key("floater-chrome-close").click().await?;
                    let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
                    Ok(())
                }
                .await;

                // Deleted however the checks went, so that nothing is left
                // standing for the next run.
                if build.is_visible().await? {
                    alpha.press("Ctrl+B").await?;
                }
                objects::pie(alpha, &prim, &objects::DELETE).await?;
                let _deleted = alpha
                    .expect_world(&prim)
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                controlled
            })?;
        Ok(())
    }
}
