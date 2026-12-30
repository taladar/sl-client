//! End-to-end test of the Places window ([[viewer-places-landmarks]]): a
//! landmark made where the avatar stands, filed in a folder of its own,
//! teleported to by a double click, made a pick of and deleted, with the visit
//! in the teleport history.
//!
//! Both flavours, because they write a landmark's body differently and make a
//! folder by different roads.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::ImitatedGrid;
    use sl_fake_grid::scenario::STOCK_PARCEL_NAME;
    use sl_viewer_driver::Viewer;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// The landmark's name.
    const NAME: &str = "Quiet Pier";

    /// The folder the stage files it in.
    const FOLDER: &str = "Trips";

    /// Wait until the grid holds the landmark in the folders `wanted`, one per
    /// copy.
    async fn expect_filed_in(stage: &Stage, wanted: &[&str]) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let held: Vec<String> = stage
                .agent("Alpha")
                .await?
                .with_sim(|sim| {
                    let tree = sim.agent_inventory();
                    tree.items()
                        .filter(|item| item.item_type == 3 && item.name == NAME)
                        .filter_map(|item| tree.folder(item.folder_id))
                        .map(|folder| folder.name.clone())
                        .collect()
                })
                .await;
            if held == wanted {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the landmark is in {held:?}, not {wanted:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait for the notification `name` and answer it with OK.
    async fn agree(alpha: &Viewer, name: &str) -> Result<(), BodyError> {
        let _asked = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show(name)
            .await?;
        let _agreed = alpha.ui().test_id("toast-button:OK").click().await?;
        Ok(())
    }

    /// Pick the entry `key` of the open menu.
    async fn pick(alpha: &Viewer, key: &str) -> Result<(), BodyError> {
        let _picked = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key(key))
            .timeout(WAIT)
            .click()
            .await?;
        Ok(())
    }

    /// The whole life of a landmark.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_landmark_is_made_visited_and_deleted(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("places", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                // Made at once, then named and filed in a folder made for it.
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
                let _asked = form
                    .test_id("create-landmark-new-folder:button")
                    .click()
                    .await?;
                let _prompt = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("CreateLandmarkFolder")
                    .await?;
                let _typed = alpha.ui().test_id("toast-input:field").fill(FOLDER).await?;
                let _made = alpha.ui().test_id("toast-button:OK").click().await?;
                let _picked = alpha
                    .expect(&form.test_id("create-landmark-folder:combo"))
                    .timeout(WAIT)
                    .to_contain_text(FOLDER)
                    .await?;
                let _saved = form.test_id("create-landmark-ok:button").click().await?;
                let _closed = alpha.expect(&form).timeout(WAIT).to_be_hidden().await?;
                expect_filed_in(stage, &[FOLDER]).await?;

                // A second one of the same spot is refused.
                let _again = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-landmark-here"])
                    .await?;
                agree(alpha, "LandmarkAlreadyExists").await?;

                // Listed in its folder, which a click opens.
                let _opened = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-places"])
                    .await?;
                let window = alpha.ui().window("places");
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let _open = window
                    .get(Locator::role(Role::ListItem).name_containing(FOLDER))
                    .timeout(WAIT)
                    .click()
                    .await?;
                let row = window
                    .get(Locator::role(Role::ListItem).name_containing(NAME))
                    .timeout(WAIT);
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;

                // Visited, and so in the history, from where it can be again.
                let _asked = row.double_click().await?;
                agree(alpha, "TeleportFromLandmark").await?;
                let _history = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-teleport-history"])
                    .await?;
                let visit = window
                    .get(Locator::role(Role::ListItem).name_containing(STOCK_PARCEL_NAME))
                    .timeout(WAIT);
                let _noted = alpha.expect(&visit).timeout(WAIT).to_be_visible().await?;
                let _asked = visit.double_click().await?;
                agree(alpha, "TeleportToHistoryEntry").await?;

                // Forgotten.
                let _menu = visit.right_click().await?;
                pick(alpha, "places-menu-forget").await?;
                let _gone = alpha.expect(&visit).timeout(WAIT).to_be_hidden().await?;

                // A pick of it, in the own profile.
                let _landmarks = window
                    .get(Locator::role(Role::Tab).name_key("places-tab-landmarks"))
                    .click()
                    .await?;
                let _menu = row.right_click().await?;
                pick(alpha, "places-menu-create-pick").await?;
                let made = alpha.ui().locator(Locator::role(Role::Tab).named(NAME));
                let _picked = alpha.expect(&made).timeout(WAIT).to_be_visible().await?;

                // Deleted by the button, into the Trash.
                let _back = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-teleport-history"])
                    .await?;
                let _landmarks = window
                    .get(Locator::role(Role::Tab).name_key("places-tab-landmarks"))
                    .click()
                    .await?;
                let _selected = row.click().await?;
                let delete = window.test_id("places-delete:button");
                let _live = alpha.expect(&delete).timeout(WAIT).to_be_enabled().await?;
                let _deleted = delete.click().await?;
                expect_filed_in(stage, &["Trash"]).await?;
                let _gone = alpha.expect(&row).timeout(WAIT).to_be_hidden().await?;
                Ok(())
            })?;
        Ok(())
    }
}
