//! End-to-end tests for the estate owner's Telehub window
//! ([[test-e2e-live-opensim-telehub]]): the region's telehub, the object
//! incoming teleports are routed to, and its spawn points, written over the
//! estate's `telehub` methods (`EstateOwnerMessage`) and read back from the
//! `TelehubInfo` every one of them is answered with.
//!
//! The estate owner rezzes a prim and, from About Region's Region tab,
//! opens Manage Telehub: the region has no telehub, Connect Telehub makes the
//! selected prim one and the window names it, and Add Spawn on a second prim
//! records that prim's place as a spawn point, listed as its offset from the
//! telehub. The second prim is then deleted, as the window's own help says it
//! may be, and the window opened again still names the telehub and lists the
//! spawn point: what it reads is what the grid kept. Remove Spawn empties the
//! list and Disconnect leaves the region with no telehub.
//!
//! On the fake grid, whose estate owner the viewer is, and on the local
//! OpenSim (`SL_E2E_GRID=opensim`, nextest's `live-opensim` profile, which
//! hands it the `estate-owner` avatar). The live run moves to `East Region`
//! first: `Default Region` keeps a telehub other tests and the `estate`
//! census rely on, and connecting one replaces it. It leaves the region with
//! no telehub, as it found it, however the checks went.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role, WorldLocator};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_proto::Uuid;
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::estate_owner::test as estate;
    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// Where the live run works: a region of the local grid's estate with no
    /// telehub of its own, away from the border the vehicle test rides over.
    const LIVE_SPOT: (&str, [u16; 3]) = ("East Region", [40, 40, 30]);

    /// The name of the prim made the telehub (with the run's stamp).
    const HUB: &str = "Telehub Hub";

    /// The name of the prim whose place becomes a spawn point.
    const SPAWN: &str = "Telehub Spawn";

    /// The status line of a region with no telehub.
    const NOT_CONNECTED: &str = "No telehub connected.";

    /// How far a listed spawn point may be from the offset the two prims
    /// stand at, per axis, in metres: the list shows one decimal.
    const SPAWN_SLOP_M: f32 = 0.11;

    /// The Telehub window.
    fn telehub_window(alpha: &Viewer) -> UiLocator {
        alpha.ui().window("telehub")
    }

    /// One of the Telehub window's buttons, by its caption's key.
    fn button(window: &UiLocator, key: &str) -> UiLocator {
        window.test_id(&format!("telehub-button:{key}"))
    }

    /// The Telehub window's status line, when it reads `text`.
    fn status(window: &UiLocator, text: &str) -> UiLocator {
        window.get(Locator::role(Role::Text).name_containing(text))
    }

    /// The spawn points' table.
    fn spawn_table(window: &UiLocator) -> UiLocator {
        window.test_id("telehub-spawn-points:table")
    }

    /// The spawn points the window lists, as it shows them. The table keeps
    /// a pool of row nodes and parks the ones it does not need, nameless, so
    /// only the named ones are spawn points.
    async fn listed(window: &UiLocator) -> Result<Vec<String>, BodyError> {
        let nodes = spawn_table(window)
            .get(Locator::role(Role::ListItem))
            .nodes()
            .await?;
        Ok(nodes
            .into_iter()
            .filter_map(|node| node.name)
            .filter(|name| !name.trim().is_empty())
            .collect())
    }

    /// Wait until the window lists `count` spawn points, and return them.
    async fn until_listed(window: &UiLocator, count: usize) -> Result<Vec<String>, BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let names = listed(window).await?;
            if names.len() == count {
                return Ok(names);
            }
            if started.elapsed() >= WAIT {
                return Err(format!(
                    "the telehub window lists {names:?}, not {count} spawn points"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Open the Telehub window from About Region's Region tab on `region`,
    /// and close About Region, leaving the Telehub window. The window asks
    /// the region afresh each time it opens.
    async fn open_telehub(alpha: &Viewer, region: Uuid) -> Result<UiLocator, BodyError> {
        let about = estate::open_tab(alpha, region, "about-region-tab-region").await?;
        let _asked = about
            .test_id("about-region-button:about-region-manage-telehub")
            .timeout(WAIT)
            .click()
            .await?;
        let window = telehub_window(alpha);
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        estate::close_window(alpha, &about).await?;
        Ok(window)
    }

    /// Wait until the window says the region has no telehub, and lists no
    /// spawn point.
    async fn reads_unconnected(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
        let _said = alpha
            .expect(&status(window, NOT_CONNECTED))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        let _greyed = alpha
            .expect(&button(window, "telehub-disconnect"))
            .timeout(WAIT)
            .to_be_disabled()
            .await?;
        let _none = until_listed(window, 0).await?;
        Ok(())
    }

    /// Wait until the window says the region's telehub is `hub`.
    async fn reads_connected_to(
        alpha: &Viewer,
        window: &UiLocator,
        hub: &str,
    ) -> Result<(), BodyError> {
        // Fluent isolates the object's name in the line with U+2068 / U+2069,
        // so the name is looked for on its own: only the status line names it.
        let line = window.get(Locator::role(Role::Text).name_containing(hub));
        let _said = alpha.expect(&line).timeout(WAIT).to_be_visible().await?;
        let _live = alpha
            .expect(&button(window, "telehub-disconnect"))
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        Ok(())
    }

    /// A spawn point as the list shows it: three numbers, one decimal each.
    fn parse_spawn(row: &str) -> Result<[f32; 3], BodyError> {
        let numbers: Vec<f32> = row
            .split(',')
            .map(|part| part.trim().parse::<f32>())
            .collect::<Result<_, _>>()
            .map_err(|error| format!("the spawn point {row:?} is not three numbers: {error}"))?;
        let [x, y, z] = numbers.as_slice() else {
            return Err(format!("the spawn point {row:?} is not three numbers").into());
        };
        Ok([*x, *y, *z])
    }

    /// Where `prim` stands, region-local.
    async fn position_of(prim: &WorldHandle) -> Result<[f32; 3], BodyError> {
        Ok(prim
            .node()
            .await?
            .position
            .ok_or("a prim of the test has no position")?)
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

    /// Close the Build window with its ✕, if it is open.
    async fn close_build(alpha: &Viewer, build: &UiLocator) -> Result<(), BodyError> {
        if build.is_visible().await? {
            estate::close_window(alpha, build).await?;
        }
        Ok(())
    }

    /// The checks, on the hub prim `hub` just rezzed, named and selected in
    /// the open Build window: Connect, Add Spawn on a second prim (stored in
    /// `spawn_prim` for the clean-up), the spawn point kept when its prim is
    /// deleted and the window opened again, Remove Spawn and Disconnect.
    async fn connect_spawn_and_disconnect(
        stage: &Stage,
        alpha: &Viewer,
        (region, build): (Uuid, &UiLocator),
        (hub_name, hub): (&str, &WorldHandle),
        spawn_prim: &mut Option<WorldHandle>,
    ) -> Result<(), BodyError> {
        let window = open_telehub(alpha, region).await?;
        reads_unconnected(alpha, &window).await?;
        let _connected = button(&window, "telehub-connect")
            .timeout(WAIT)
            .click()
            .await?;
        reads_connected_to(alpha, &window, hub_name).await?;
        let _none = until_listed(&window, 0).await?;

        // The window opens over the Build window's General tab, so it is
        // closed while the second prim is placed and named, and opened again
        // (asking the region afresh) once that prim is selected.
        estate::close_window(alpha, &window).await?;
        let _spot = objects::place_a_prim(stage, alpha, build, None).await?;
        let spawn_id = objects::the_selected_prim(alpha).await?;
        let spawn = alpha
            .world()
            .locator(WorldLocator::full_id(spawn_id))
            .timeout(WAIT);
        *spawn_prim = Some(spawn.clone());
        let _named = objects::name_it(stage, alpha, build, SPAWN).await?;
        let window = open_telehub(alpha, region).await?;
        reads_connected_to(alpha, &window, hub_name).await?;
        let _added = button(&window, "telehub-add-spawn")
            .timeout(WAIT)
            .click()
            .await?;
        let rows = until_listed(&window, 1).await?;
        let row = rows.first().ok_or("the spawn point list is empty")?;
        let listed = parse_spawn(row)?;
        let hub_at = position_of(hub).await?;
        let spawn_at = position_of(&spawn).await?;
        let offset: Vec<f32> = spawn_at
            .iter()
            .zip(hub_at)
            .map(|(spawn, hub)| spawn - hub)
            .collect();
        let off = listed
            .iter()
            .zip(&offset)
            .any(|(listed, offset)| (listed - offset).abs() > SPAWN_SLOP_M);
        if off {
            return Err(format!(
                "the spawn point is listed at {listed:?} from the telehub, which stands at \
                 {hub_at:?}, and its prim stands {offset:?} from it, at {spawn_at:?}"
            )
            .into());
        }

        // The spawn point is a place, not the prim: delete the prim, and the
        // region, asked again, still has it.
        close_build(alpha, build).await?;
        delete_if_standing(alpha, &spawn).await?;
        estate::close_window(alpha, &window).await?;
        let window = open_telehub(alpha, region).await?;
        reads_connected_to(alpha, &window, hub_name).await?;
        let kept = until_listed(&window, 1).await?;
        if kept != rows {
            return Err(format!("the spawn point {rows:?} was kept as {kept:?}").into());
        }

        let _picked = spawn_table(&window)
            .get(Locator::role(Role::ListItem).name_containing(row.as_str()))
            .click()
            .await?;
        let _removed = button(&window, "telehub-remove-spawn")
            .timeout(WAIT)
            .click()
            .await?;
        let _emptied = until_listed(&window, 0).await?;
        reads_connected_to(alpha, &window, hub_name).await?;

        let _disconnected = button(&window, "telehub-disconnect")
            .timeout(WAIT)
            .click()
            .await?;
        reads_unconnected(alpha, &window).await?;
        estate::close_window(alpha, &window).await
    }

    /// After a check failed: if the region's telehub is still the hub prim
    /// `hub_name`, disconnect it, so that the region is left as it was found.
    async fn disconnect_if_ours(
        alpha: &Viewer,
        region: Uuid,
        hub_name: &str,
    ) -> Result<(), BodyError> {
        let window = telehub_window(alpha);
        let window = if window.is_visible().await? {
            window
        } else {
            open_telehub(alpha, region).await?
        };
        if reads_connected_to(alpha, &window, hub_name).await.is_ok() {
            let _disconnected = button(&window, "telehub-disconnect")
                .timeout(WAIT)
                .click()
                .await?;
            reads_unconnected(alpha, &window).await?;
        }
        estate::close_window(alpha, &window).await
    }

    /// **The telehub and its spawn point**: the estate owner, in a region
    /// with no telehub, connects a prim it rezzed as the telehub, records a
    /// second prim's place as a spawn point at the offset between the two,
    /// deletes that prim and finds the spawn point kept, removes it and
    /// disconnects the telehub. Both prims are deleted, and a telehub left
    /// connected by a failed check disconnected, however the checks went.
    async fn the_owner_connects_a_telehub_and_records_a_spawn_point(
        stage: &Stage,
    ) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        objects::arrived(alpha).await?;
        if stage.on_grid() != Grid::Fake {
            sit::teleport_to(alpha, LIVE_SPOT).await?;
        }
        let region = estate::region_id(alpha).await?;

        // Nothing is connected over a telehub of somebody else's.
        let window = open_telehub(alpha, region).await?;
        reads_unconnected(alpha, &window).await.map_err(|error| {
            format!("the region must have no telehub before the test connects one: {error}")
        })?;
        estate::close_window(alpha, &window).await?;

        let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
        let hub_id = objects::the_selected_prim(alpha).await?;
        let hub = alpha
            .world()
            .locator(WorldLocator::full_id(hub_id))
            .timeout(WAIT);
        let mut hub_name = None;
        let mut spawn_prim = None;
        let checked: Result<(), BodyError> = async {
            let name = objects::name_it(stage, alpha, &build, HUB).await?;
            hub_name = Some(name.clone());
            connect_spawn_and_disconnect(
                stage,
                alpha,
                (region, &build),
                (&name, &hub),
                &mut spawn_prim,
            )
            .await
        }
        .await;

        if checked.is_err()
            && let Some(name) = &hub_name
        {
            disconnect_if_ours(alpha, region, name).await?;
        }
        close_build(alpha, &build).await?;
        if let Some(spawn) = &spawn_prim {
            delete_if_standing(alpha, spawn).await?;
        }
        delete_if_standing(alpha, &hub).await?;
        checked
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

    /// **The telehub and its spawn point, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_connects_a_telehub_and_records_a_spawn_point() -> Result<(), TestError> {
        fake("telehub").run(the_owner_connects_a_telehub_and_records_a_spawn_point)?;
        Ok(())
    }

    /// **The telehub and its spawn point, on the local OpenSim**, in
    /// `East Region`.
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_connects_a_telehub_and_records_a_spawn_point() -> Result<(), TestError> {
        live("telehub_live").run(the_owner_connects_a_telehub_and_records_a_spawn_point)?;
        Ok(())
    }

    /// A listed spawn point reads back as its three numbers, and anything
    /// else is refused.
    #[test]
    fn a_listed_spawn_point_parses_as_three_numbers() -> Result<(), BodyError> {
        let parsed = parse_spawn("1.5, -2.0, 0.3")?;
        assert!(
            parsed
                .iter()
                .zip([1.5_f32, -2.0, 0.3])
                .all(|(got, wanted)| (got - wanted).abs() < 1e-6),
            "{parsed:?}"
        );
        for refused in ["1.5, -2.0", "1.5, x, 0.3"] {
            let _error = parse_spawn(refused)
                .err()
                .ok_or_else(|| format!("{refused:?} was read as a spawn point"))?;
        }
        Ok(())
    }
}
