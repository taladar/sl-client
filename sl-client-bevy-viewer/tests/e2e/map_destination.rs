//! End-to-end test of a place a running script points at
//! ([[viewer-world-map-script-destination]]): a touched signpost calls
//! `llMapDestination`, the world map opens there without moving the agent, and
//! its Teleport button goes there; a request whose flags ask for no map is
//! tracked with the map left shut.
//!
//! Both flavours, because they answer the search for the region differently
//! (`book/src/gridspec/world-map.md`).

#[cfg(test)]
mod test {
    use core::time::Duration;
    use std::time::Instant;

    use serde_json::json;
    use sl_automation_proto::{LogStream, Probe};
    use sl_e2e::{Stage, StageBuilder};
    use sl_fake_grid::world::{
        TaskInventory, box_prim, default_object_properties, region_wide_parcel,
    };
    use sl_fake_grid::{ImitatedGrid, RegionConfig, RegionFixture};
    use sl_proto::{
        AgentKey, AssetKey, Direction, InventoryKey, ObjectKey, OwnerKey, ParcelKey,
        RegionCoordinates, RegionLocalObjectId, RegionLocalParcelId, RegionName,
        ScriptTeleportFlags, ScriptTeleportRequest, TaskInventoryItem, Uuid, Vector,
    };

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a teleport may take, handover included.
    const TELEPORT: Duration = Duration::from_secs(120);

    /// The region ten regions east of home, which the map has not heard of.
    const FAR: &str = "Far Region";

    /// The scripted prim's name.
    const SIGNPOST: &str = "Signpost";

    /// The signpost's region-local id.
    const POST: RegionLocalObjectId = RegionLocalObjectId(0x7F0);

    /// A script that points whoever touches it at a place in [`FAR`], in
    /// another case than the region's own.
    const SOURCE: &str = "default
{
    touch_start(integer touches)
    {
        llMapDestination(\"far region\", <100.0, 200.0, 30.0>, ZERO_VECTOR);
    }
}
";

    /// The home region: one public parcel, and the signpost with its script
    /// running.
    fn home() -> Result<RegionConfig, TestError> {
        let owner = AgentKey::from(Uuid::from_u128(0x7F00));
        let post = ObjectKey::from(Uuid::from_u128(0x7F05));
        let asset = AssetKey::from(Uuid::from_u128(0x7F06));
        let mut fixture = RegionFixture::new();
        fixture.world.add_parcel(
            region_wide_parcel(RegionLocalParcelId(1), OwnerKey::Agent(owner), "Signposts"),
            ParcelKey::from(Uuid::from_u128(0x7F0A)),
            0.0,
        );
        let mut object = box_prim(
            POST,
            post,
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
        let mut properties = default_object_properties(&object);
        SIGNPOST.clone_into(&mut properties.name);
        object.properties = Some(properties);
        fixture.world.objects.push(object);
        let item = TaskInventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(0x7F07)),
            parent_task: post,
            asset_id: Some(asset),
            name: "Script".to_owned(),
            ..sl_fake_grid::scenario::stock_script_item()
        };
        let mut contents = TaskInventory::stated(1, vec![item.clone()]);
        let _running = contents.running.insert(item.item_id);
        fixture
            .world
            .add_task_inventory(POST, contents)
            .map_err(|_contents| "the signpost is not in the region")?;
        let _previous = fixture.assets.insert(asset, SOURCE.as_bytes().to_vec());
        Ok(fixture.into_region(RegionConfig::default()))
    }

    /// The signpost is touched, the map opens at its place, and Teleport goes
    /// there. A request that asks for no map then leaves it shut, and it shows
    /// that place when the user opens it.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_touched_signpost_opens_the_map_at_its_place(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("map_destination", flavour);
        let home = home()?;
        let region = home.name.clone();
        let far = RegionConfig {
            name: FAR.to_owned(),
            grid_x: home.grid_x.saturating_add(10),
            grid_y: home.grid_y,
            ..RegionConfig::default()
        };
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(home)
            .region(far)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let map = alpha.ui().window("worldmap");
                let location = map.test_id("worldmap-location");
                let _touched = alpha
                    .world()
                    .object_named(SIGNPOST)
                    .timeout(WAIT)
                    .touch()
                    .await?;
                let _opened = alpha.expect(&map).timeout(WAIT).to_be_visible().await?;
                let _found = alpha
                    .expect(&location)
                    .timeout(WAIT)
                    .to_contain_text(FAR)
                    .await?;
                // Nobody is teleported by it.
                let _here = alpha
                    .expect_state(Probe::Agent)
                    .at("/region/name")
                    .to_equal(json!(region))
                    .await?;
                let _asked = map
                    .test_id("worldmap-button:teleport-selected")
                    .click()
                    .await?;
                let _closed = alpha.expect(&map).to_be_hidden().await?;
                let _arrived = alpha
                    .expect_state(Probe::Agent)
                    .at("/region/name")
                    .timeout(TELEPORT)
                    .to_equal(json!(FAR))
                    .await?;

                // Back home, with no map asked for.
                let back = ScriptTeleportRequest {
                    object_name: SIGNPOST.to_owned(),
                    region_name: Some(RegionName::try_new(region.clone())?),
                    position: RegionCoordinates::new(10.0, 20.0, 30.0),
                    look_at: Direction::new(0.0, 0.0, 0.0),
                    flags: Some(ScriptTeleportFlags(0)),
                };
                let mut events = alpha.subscribe(&[LogStream::Event]).await?;
                let agent = stage.agent("Alpha").await?;
                agent
                    .with_sim(|sim| sim.send_script_teleport_request(&back, Instant::now()))
                    .await
                    .map_err(|error| format!("pointing home: {error}"))?;
                tokio::time::timeout(WAIT, async {
                    while let Some(page) = events.next().await {
                        if page
                            .entries
                            .iter()
                            .any(|entry| entry.kind == "ScriptTeleport")
                        {
                            return Ok(());
                        }
                    }
                    Err("the viewer's event log ended")
                })
                .await
                .map_err(|_elapsed| "the viewer was never pointed home")??;
                let _shut = alpha.expect(&map).to_be_hidden().await?;
                let _by_hand = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-world-map"])
                    .await?;
                let _shown = alpha.expect(&map).timeout(WAIT).to_be_visible().await?;
                let _home = alpha
                    .expect(&location)
                    .timeout(WAIT)
                    .to_contain_text(&region)
                    .await?;
                Ok(())
            })?;
        Ok(())
    }
}
