//! End-to-end tests of the Appearance window ([[viewer-outfit-editor]]): what
//! is worn listed from the Current Outfit Folder, saved as a new outfit under
//! My Outfits, and the outfit then named as the one worn.
//!
//! Both flavours, because they make the outfit's folder by different roads:
//! Second Life over AIS3, under an id of the grid's own, OpenSim over UDP
//! under the viewer's. A clothing layer's move ([[viewer-outfit-layer-reorder]])
//! rewrites its links by the same two roads.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::ImitatedGrid;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// The name the outfit is saved under.
    const OUTFIT: &str = "Beach Day";

    /// Save As makes an outfit of what is worn: the window opens on what is
    /// worn from Avatar ▸ Now Wearing, the saved outfit is listed with its
    /// contents, is named as the outfit worn, and has nothing left to save.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn what_is_worn_is_saved_as_an_outfit(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("save_outfit", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _opened = alpha
                    .menu_path(&["menu-bar-avatar", "menu-bar-now-wearing"])
                    .await?;
                let window = alpha.ui().window("appearance");
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let shape = window
                    .get(Locator::role(Role::ListItem).name_containing("Shape"))
                    .nth(0)
                    .timeout(WAIT);
                let _worn = alpha.expect(&shape).timeout(WAIT).to_be_visible().await?;
                let status = window.test_id("appearance:status").timeout(WAIT);
                let _unsaved = alpha
                    .expect(&status)
                    .timeout(WAIT)
                    .to_contain_text("no saved outfit")
                    .await?;
                let save = window.test_id("appearance-save:button");
                let _nothing_to_save_into = alpha.expect(&save).to_be_disabled().await?;

                let _asked = window.test_id("appearance-save-as:button").click().await?;
                let _prompt = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("SaveOutfitAs")
                    .await?;
                let _named = alpha.ui().test_id("toast-input:field").fill(OUTFIT).await?;
                let _saved = alpha.ui().test_id("toast-button:OK").click().await?;

                let _named_as_worn = alpha
                    .expect(&status)
                    .timeout(WAIT)
                    .to_contain_text(OUTFIT)
                    .await?;
                let outfits =
                    window.get(Locator::role(Role::Tab).name_key("appearance-tab-outfits"));
                let _tab = outfits.click().await?;
                let row = window
                    .get(Locator::role(Role::ListItem).name_containing(OUTFIT))
                    .timeout(WAIT);
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let _open = row.click().await?;
                let _contents = alpha.expect(&shape).timeout(WAIT).to_be_visible().await?;
                // Saved whole: the outfit holds exactly what is worn.
                let _unchanged = alpha
                    .expect(&status)
                    .timeout(WAIT)
                    .to_have_text(&format!("Now wearing: \u{2068}{OUTFIT}\u{2069}"))
                    .await?;
                let _nothing_left = alpha.expect(&save).timeout(WAIT).to_be_disabled().await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The shirt every stock account has.
    const FIRST_SHIRT: &str = "Fixture Shirt";
    /// The one the stage adds.
    const SECOND_SHIRT: &str = "Second Shirt";

    /// The order tokens of the Current Outfit Folder's links to the two shirts
    /// as the grid holds them, first shirt first.
    async fn shirt_tokens(stage: &Stage) -> Result<Vec<String>, BodyError> {
        Ok(stage
            .agent("Alpha")
            .await?
            .with_sim(|sim| {
                let tree = sim.agent_inventory();
                [FIRST_SHIRT, SECOND_SHIRT]
                    .into_iter()
                    .filter_map(|name| {
                        let shirt = tree
                            .items()
                            .find(|item| item.name == name && item.item_type == 5)?;
                        tree.items()
                            .find(|item| {
                                item.item_type == 24 && item.asset_id == shirt.item_id.uuid()
                            })
                            .map(|link| link.description.clone())
                    })
                    .collect()
            })
            .await)
    }

    /// Wait until the grid holds the two shirts' tokens as `wanted`.
    async fn expect_tokens(stage: &Stage, wanted: [&str; 2]) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        loop {
            let held = shirt_tokens(stage).await?;
            if held == wanted {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the grid holds {held:?}, not {wanted:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Two shirts put on from Add More are layers of one slot, the second over
    /// the first; the second one's down arrow puts it under the first in the
    /// list and in the grid's Current Outfit Folder, and its up arrow back.
    /// An end of the stack has no arrow pointing out of it.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_clothing_layer_moves_by_its_arrows(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("move_layer", flavour);
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let now = agent.now();
                agent
                    .with_sim(|sim| -> Result<(), BodyError> {
                        let mut shirt = sim
                            .agent_inventory()
                            .items()
                            .find(|item| item.name == FIRST_SHIRT && item.item_type == 5)
                            .ok_or("the stock account has no shirt")?
                            .clone();
                        shirt.item_id =
                            sl_proto::InventoryKey::from(sl_proto::Uuid::from_u128(0x5EC0_4D00));
                        SECOND_SHIRT.clone_into(&mut shirt.name);
                        sim.agent_inventory_mut().insert_item(shirt.clone());
                        sim.agent_inventory_mut().step_version(shirt.folder_id);
                        sim.send_inventory_item_created(
                            core::slice::from_ref(&shirt),
                            sl_proto::TransactionId::from(sl_proto::Uuid::nil()),
                            true,
                            now,
                        )?;
                        Ok(())
                    })
                    .await?;
                let _opened = alpha
                    .menu_path(&["menu-bar-avatar", "menu-bar-now-wearing"])
                    .await?;
                let window = alpha.ui().window("appearance");
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let row = |name: &str| {
                    window
                        .get(Locator::role(Role::ListItem).name_containing(name))
                        .timeout(WAIT)
                };
                let add_more =
                    window.get(Locator::role(Role::Tab).name_key("appearance-tab-add-more"));
                let _tab = add_more.click().await?;
                for shirt in [FIRST_SHIRT, SECOND_SHIRT] {
                    let _listed = alpha
                        .expect(&row(shirt))
                        .timeout(WAIT)
                        .to_be_visible()
                        .await?;
                    let _worn = row(shirt).double_click().await?;
                    let _marked = alpha
                        .expect(&row(&format!("{shirt} (worn)")))
                        .timeout(WAIT)
                        .to_be_visible()
                        .await?;
                }
                expect_tokens(stage, ["@400", "@401"]).await?;

                let wearing =
                    window.get(Locator::role(Role::Tab).name_key("appearance-tab-wearing"));
                let _tab = wearing.click().await?;
                let second = row(SECOND_SHIRT);
                let _listed = alpha.expect(&second).timeout(WAIT).to_be_visible().await?;
                let up = second.test_id("appearance-move-out:button");
                let down = second.test_id("appearance-move-in:button");
                let _top = alpha.expect(&up).timeout(WAIT).to_be_hidden().await?;
                let _moved_in = down.click().await?;
                expect_tokens(stage, ["@401", "@400"]).await?;
                let _bottom = alpha.expect(&down).timeout(WAIT).to_be_hidden().await?;
                let _moved_out = up.click().await?;
                expect_tokens(stage, ["@400", "@401"]).await?;
                let _top_again = alpha.expect(&up).timeout(WAIT).to_be_hidden().await?;
                Ok(())
            })?;
        Ok(())
    }
}
