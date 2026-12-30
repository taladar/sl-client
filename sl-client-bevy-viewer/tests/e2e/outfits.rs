//! End-to-end tests of the Appearance window ([[viewer-outfit-editor]]): what
//! is worn listed from the Current Outfit Folder, saved as a new outfit under
//! My Outfits, and the outfit then named as the one worn.
//!
//! Both flavours, because they make the outfit's folder by different roads:
//! Second Life over AIS3, under an id of the grid's own, OpenSim over UDP
//! under the viewer's.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{Stage, StageBuilder};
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
}
