//! End-to-end test of what the world map tracks
//! ([[viewer-world-map-tracking-teleport]]): a friend ten regions away and a
//! landmark, both picked from the map's lists, a teleport to the landmark, and
//! the map closing on it.
//!
//! Both flavours, because they tell a tracker of a friend differently
//! (`book/src/gridspec/friends.md`).

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{Locator, LogStream, Probe, Role};
    use sl_e2e::{BodyError, FIRST_NAME, Stage, StageBuilder};
    use sl_fake_grid::{ImitatedGrid, RegionConfig};
    use sl_viewer_driver::{UiLocator, Viewer};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a teleport may take, handover included.
    const TELEPORT: Duration = Duration::from_secs(120);

    /// The region ten regions east of home, from which nobody there is seen.
    const FAR: &str = "Far Region";

    /// The landmark's name.
    const NAME: &str = "Quiet Pier";

    /// Open the closed world map.
    async fn open_map(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        let _opened = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        let map = alpha.ui().window("worldmap");
        let _shown = alpha.expect(&map).timeout(WAIT).to_be_visible().await?;
        Ok(map)
    }

    /// Press the map's Teleport button, and wait for the map to close and the
    /// agent to be in `region`.
    async fn teleport(alpha: &Viewer, map: &UiLocator, region: &str) -> Result<(), BodyError> {
        let _asked = map
            .test_id("worldmap-button:teleport-selected")
            .click()
            .await?;
        let _closed = alpha.expect(map).to_be_hidden().await?;
        let _arrived = alpha
            .expect_state(Probe::Agent)
            .at("/region/name")
            .timeout(TELEPORT)
            .to_equal(json!(region))
            .await?;
        Ok(())
    }

    /// A friend, then a landmark.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_friend_and_a_landmark_are_tracked_from_the_map(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("map_tracking", flavour);
        let home = RegionConfig::default();
        let region = home.name.clone();
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .viewer("Beta")
            .region(home.clone())
            .region(RegionConfig {
                name: FAR.to_owned(),
                grid_x: home.grid_x.saturating_add(10),
                ..home
            })
            .configure_grid(move |grid| {
                grid.imitates(flavour)
                    .friends((FIRST_NAME, "Alpha"), (FIRST_NAME, "Beta"))
            })
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                // A landmark of home, where Beta stays.
                let _here = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-landmark-here"])
                    .await?;
                let form = alpha
                    .ui()
                    .locator(Locator::role(Role::Window).name_key("create-landmark-title"));
                let _shown = alpha.expect(&form).timeout(WAIT).to_be_visible().await?;
                let _named = form
                    .test_id("create-landmark-name:field")
                    .fill(NAME)
                    .await?;
                let _saved = form.test_id("create-landmark-ok:button").click().await?;
                let _done = alpha.expect(&form).timeout(WAIT).to_be_hidden().await?;

                let map = open_map(alpha).await?;
                let search = map.test_id("worldmap:search").role(Role::Textbox);
                let _typed = search.fill(FAR).await?;
                search.press("Enter").await?;
                let _picked = map
                    .get(Locator::role(Role::ListItem).named(FAR))
                    .timeout(WAIT)
                    .click()
                    .await?;
                teleport(alpha, &map, FAR).await?;

                // The friend is found by the grid's word alone.
                let map = open_map(alpha).await?;
                let friends = map.test_id("worldmap-friends:combo");
                let landmarks = map.test_id("worldmap-landmarks:combo");
                let location = map.test_id("worldmap-location");
                let _tracked = friends
                    .select_option(Locator::role(Role::ListItem).name_containing("Beta"))
                    .await?;
                let _found = alpha
                    .expect(&location)
                    .timeout(WAIT)
                    .to_contain_text(&region)
                    .await?;
                // The coarse locations of the region Alpha is in say nothing
                // of a friend in another: the map keeps to the grid's word.
                let mut log = alpha.events().await?;
                for _update in 0..2 {
                    let _coarse = log.wait_for("CoarseLocationUpdate", WAIT).await?;
                }
                let _kept = alpha.expect(&location).to_contain_text(&region).await?;

                // Clear lets them go.
                let _cleared = map.test_id("worldmap-button:clear").click().await?;
                let _none = alpha
                    .expect(&location)
                    .to_have_text("Click the map to select a location")
                    .await?;
                let _off = alpha
                    .expect(&friends)
                    .to_contain_text("My Friends Online")
                    .await?;

                // The landmark is looked up, and gone to as itself.
                let _tracked = landmarks
                    .select_option(Locator::role(Role::ListItem).named(NAME))
                    .await?;
                let _found = alpha
                    .expect(&location)
                    .timeout(WAIT)
                    .to_contain_text(&region)
                    .await?;
                teleport(alpha, &map, &region).await?;
                let by_landmark = alpha
                    .events_from_start()
                    .read(&[LogStream::Command])
                    .await?
                    .iter()
                    .filter(|entry| entry.kind == "TeleportViaLandmark")
                    .count();
                assert_eq!(by_landmark, 1, "the teleports that named the landmark");
                Ok(())
            })?;
        Ok(())
    }
}
