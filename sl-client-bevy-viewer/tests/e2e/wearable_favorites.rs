//! End-to-end test of the Favorite Wearables window
//! ([[viewer-wearable-favorites]]): a shirt dragged in from the inventory, put
//! on and taken off by a double click, filed in a folder of its own, and taken
//! out again, with the grid's inventory holding the links and folders.
//!
//! Both flavours, because they make and delete folders by different roads:
//! Second Life over AIS3, under an id of the grid's own, OpenSim over UDP under
//! the viewer's, and only from the Trash.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::ImitatedGrid;
    use sl_viewer_driver::Viewer;

    use crate::estate_owner::test::{close_window, inventory, item_row};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// The shirt every stock account has.
    const SHIRT: &str = "Fixture Shirt";

    /// The favorites' folder.
    const TOP: &str = "#Wearable Favorites";

    /// The folder the stage makes among the favorites.
    const FOLDER: &str = "Party";

    /// The names of the folders on the grid that hold a link to the shirt, the
    /// Current Outfit Folder left out, sorted.
    async fn folders_with_the_shirt(stage: &Stage) -> Result<Vec<String>, BodyError> {
        Ok(stage
            .agent("Alpha")
            .await?
            .with_sim(|sim| {
                let tree = sim.agent_inventory();
                let mut names: Vec<String> = tree
                    .items()
                    .filter(|item| item.item_type == 24 && item.name == SHIRT)
                    .filter_map(|link| tree.folder(link.folder_id))
                    .filter(|folder| folder.name == TOP || folder.name == FOLDER)
                    .map(|folder| folder.name.clone())
                    .collect();
                names.sort();
                names
            })
            .await)
    }

    /// Wait until exactly the favorites folders `wanted` hold the shirt on the
    /// grid.
    async fn expect_filed_in(stage: &Stage, wanted: &[&str]) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let held = folders_with_the_shirt(stage).await?;
            if held == wanted {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the shirt is filed in {held:?}, not {wanted:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the grid has as many folders named `name` as `wanted`.
    async fn expect_folders(stage: &Stage, name: &str, wanted: usize) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let count = stage
                .agent("Alpha")
                .await?
                .with_sim(|sim| {
                    sim.agent_inventory()
                        .folders()
                        .filter(|folder| folder.name == name)
                        .count()
                })
                .await;
            if count == wanted {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("{count} folders named {name}, not {wanted}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Pick `entry` in the open context menu.
    async fn pick(alpha: &Viewer, entry: Locator) -> Result<(), BodyError> {
        let _picked = alpha.ui().locator(entry).timeout(WAIT).click().await?;
        Ok(())
    }

    /// The whole life of a favorite: dropped onto the list, worn and taken off
    /// there, assigned to a new folder, removed with the folder and by itself,
    /// and added again from the inventory's menu.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_favorite_is_kept_worn_and_filed(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("wearable_favorites", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                // Made at login, once, beside the animation overrider's.
                expect_folders(stage, TOP, 1).await?;
                expect_folders(stage, "#Firestorm", 1).await?;
                let _opened = alpha
                    .menu_path(&["menu-bar-avatar", "menu-bar-favorite-wearables"])
                    .await?;
                let window = alpha.ui().window("wearable-favorites");
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let hint = window.test_id("wearable-favorites:hint");
                let _empty = alpha.expect(&hint).timeout(WAIT).to_be_visible().await?;

                // The inventory opens after the window, so it stands over it.
                let tree = &inventory(alpha, SHIRT).await?;
                let source = item_row(tree, SHIRT).nth(0);
                let _listed = alpha.expect(&source).timeout(WAIT).to_be_visible().await?;
                let _dropped = source.drag_to(&hint).await?;
                expect_filed_in(stage, &[TOP]).await?;
                close_window(alpha, tree).await?;
                let row = window
                    .get(Locator::role(Role::ListItem).name_containing(SHIRT))
                    .timeout(WAIT);
                let worn = window
                    .get(Locator::role(Role::ListItem).name_containing("Shirt (worn)"))
                    .timeout(WAIT);
                let _favorite = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let _filled = alpha.expect(&hint).timeout(WAIT).to_be_hidden().await?;

                // On and off again.
                let _put_on = row.double_click().await?;
                let _marked = alpha.expect(&worn).timeout(WAIT).to_be_visible().await?;
                let _taken_off = row.double_click().await?;
                let _unmarked = alpha.expect(&worn).timeout(WAIT).to_be_hidden().await?;

                // A folder of its own, shown as soon as it is made.
                let rename = window.test_id("wearable-favorites-rename-folder:button");
                let _nothing_to_rename = alpha.expect(&rename).to_be_disabled().await?;
                let _asked = window
                    .test_id("wearable-favorites-new-folder:button")
                    .click()
                    .await?;
                let _prompt = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("FSWearableFavoritesNewFolder")
                    .await?;
                let _named = alpha.ui().test_id("toast-input:field").fill(FOLDER).await?;
                let _made = alpha.ui().test_id("toast-button:OK").click().await?;
                let folders = window.test_id("wearable-favorites-folder:combo");
                let _chosen = alpha
                    .expect(&folders)
                    .timeout(WAIT)
                    .to_contain_text(FOLDER)
                    .await?;
                let _empty = alpha.expect(&hint).timeout(WAIT).to_be_visible().await?;
                let _renamable = alpha.expect(&rename).timeout(WAIT).to_be_enabled().await?;

                // Assigned from the list of all favorites, it is in both.
                let _all = folders
                    .select_option(Locator::role(Role::ListItem).named("All Favorites"))
                    .await?;
                let _menu = row.right_click().await?;
                pick(
                    alpha,
                    Locator::role(Role::MenuItem).name_key("favorites-menu-assign"),
                )
                .await?;
                pick(alpha, Locator::role(Role::MenuItem).named(FOLDER)).await?;
                expect_filed_in(stage, &[TOP, FOLDER]).await?;

                // The folder goes with the link in it, and only that one.
                let _party = folders
                    .select_option(Locator::role(Role::ListItem).named(FOLDER))
                    .await?;
                let _filed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let _asked = window
                    .test_id("wearable-favorites-delete-folder:button")
                    .click()
                    .await?;
                let _prompt = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("FSWearableFavoritesDeleteFolder")
                    .await?;
                let _deleted = alpha.ui().test_id("toast-button:OK").click().await?;
                expect_folders(stage, FOLDER, 0).await?;
                let _back = alpha
                    .expect(&folders)
                    .timeout(WAIT)
                    .to_contain_text("All Favorites")
                    .await?;
                expect_filed_in(stage, &[TOP]).await?;

                // Removed by the button, and added again from the inventory.
                let _selected = row.click().await?;
                let remove = window.test_id("wearable-favorites-remove:button");
                let _live = alpha.expect(&remove).timeout(WAIT).to_be_enabled().await?;
                let _removed = remove.click().await?;
                expect_filed_in(stage, &[]).await?;
                let _empty = alpha.expect(&hint).timeout(WAIT).to_be_visible().await?;
                let tree = &inventory(alpha, SHIRT).await?;
                let _menu = item_row(tree, SHIRT).nth(0).right_click().await?;
                pick(
                    alpha,
                    Locator::role(Role::MenuItem).name_key("menu-inv-add-favorite"),
                )
                .await?;
                expect_filed_in(stage, &[TOP]).await?;
                close_window(alpha, tree).await?;
                let _favorite = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                Ok(())
            })?;
        Ok(())
    }
}
