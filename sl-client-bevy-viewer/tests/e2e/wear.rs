//! End-to-end tests of wearing an object from its pie
//! ([[viewer-object-wear-attach]]): More ▸ Wear, a point of More ▸ Attach ▸
//! and one of More ▸ Attach HUD ▸, each on a prim the avatar rezzed.
//!
//! Each slice sends an `ObjectAttach` of the prim; both grids send the same
//! object back worn under the same full id and file an item for it
//! ([[gridspec-attachments]]). The stage reads the prim back from the world
//! at the point it asked for, then takes it off from the inventory's Worn
//! tab, which returns it to that item.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{Locator, Probe, Role, WorldLocator, WorldNode};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_viewer_driver::Viewer;

    use crate::objects::test::{arrived, name_it, pie, rez_a_prim, the_selected_prim};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a worn or taken-off prim may take to arrive or leave.
    const SETTLE: Duration = Duration::from_secs(120);

    /// One way of wearing a prim: the name it is given, the slices that wear
    /// it, and the attachment point it has to arrive on — `None` for Wear,
    /// which leaves the point to the grid.
    struct Wearing {
        /// The name the prim is given.
        label: &'static str,
        /// The pie slices, from the prim's own pie.
        slices: &'static [&'static str],
        /// The point the prim must arrive on.
        point: Option<u8>,
    }

    /// The object pie's slices that wear a prim on the skull.
    pub(crate) const ON_THE_SKULL: &[&str] = &[
        "pie-object-more",
        "pie-object-attach",
        "pie-object-head",
        "pie-object-skull",
    ];

    /// The skull's attachment point.
    pub(crate) const SKULL: u8 = 2;

    /// The three ways the stage wears a prim.
    const WEARINGS: [Wearing; 3] = [
        Wearing {
            label: "Worn From Its Pie",
            slices: &["pie-object-more", "pie-object-wear"],
            point: None,
        },
        Wearing {
            label: "Worn On The Skull",
            slices: ON_THE_SKULL,
            point: Some(SKULL),
        },
        Wearing {
            label: "Worn On A HUD",
            slices: ON_THE_HUD,
            point: Some(31),
        },
    ];

    /// Wait until the prim `prim_id` is worn — on a HUD point or on the
    /// avatar — and return it.
    async fn worn(alpha: &Viewer, prim_id: sl_proto::Uuid) -> Result<WorldNode, BodyError> {
        let started = std::time::Instant::now();
        loop {
            let nodes = alpha
                .world()
                .locator(WorldLocator::full_id(prim_id))
                .nodes()
                .await?;
            if let Some(node) = nodes.iter().find(|node| node.attachment_point.is_some()) {
                return Ok(node.clone());
            }
            if started.elapsed() > SETTLE {
                return Err(format!("the prim was never worn: {nodes:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// How long the inventory's rows must hold still to count as settled.
    const STILL: Duration = Duration::from_secs(2);

    /// Every row of `tab`, by name and depth.
    async fn rows_of(
        tab: &sl_viewer_driver::UiLocator,
    ) -> Result<Vec<(Option<String>, Option<u32>)>, BodyError> {
        Ok(tab
            .nodes()
            .await?
            .into_iter()
            .map(|row| (row.name, row.level))
            .collect())
    }

    /// Wait until `tab`'s rows (`every_row`) list `name` under a folder — not
    /// in the flat tail of items whose place is not known yet, depth 1 — and
    /// have held still for [`STILL`]: the item filed where the grid or the
    /// viewer put it, and its Current Outfit link, where the tab shows one,
    /// in. A click on a row the tab is still rearranging lands on another.
    async fn tab_settles_with(
        every_row: &sl_viewer_driver::UiLocator,
        name: &str,
    ) -> Result<(), BodyError> {
        let started = std::time::Instant::now();
        let mut last = rows_of(every_row).await?;
        let mut since = std::time::Instant::now();
        loop {
            let filed = last
                .iter()
                .any(|(row, level)| row.as_deref() == Some(name) && level.unwrap_or(0) > 1);
            if filed && since.elapsed() >= STILL {
                return Ok(());
            }
            if started.elapsed() > WAIT {
                return Err(format!("{name:?} never settled under a folder: {last:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            let now = rows_of(every_row).await?;
            if now != last {
                last = now;
                since = std::time::Instant::now();
            }
        }
    }

    /// Leave the Build window `build` with the prim `prim_id` still selected
    /// in it, wear the prim by its pie's `slices`, and return it worn.
    pub(crate) async fn wear_by_its_pie(
        alpha: &Viewer,
        build: &sl_viewer_driver::UiLocator,
        prim_id: sl_proto::Uuid,
        slices: &[&str],
    ) -> Result<WorldNode, BodyError> {
        // Out of the field, out of the selection, out of the Build window:
        // a pie is a right click outside build mode.
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .to_equal(json!([]))
            .await?;
        alpha.press("Ctrl+B").await?;
        let _closed = alpha.expect(build).to_be_hidden().await?;
        let rezzed = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT);
        pie(alpha, &rezzed, slices).await?;
        worn(alpha, prim_id).await
    }

    /// Rez a prim, name it, and wear it the way `wearing` says from its pie;
    /// it has to come back worn under its own full id, at the point asked
    /// for, and listed on the Worn tab. Then take it off from that tab. On a
    /// live grid its item is then deleted.
    async fn wear_one(stage: &Stage, alpha: &Viewer, wearing: &Wearing) -> Result<(), BodyError> {
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let prim_id = the_selected_prim(alpha).await?;
        let name = name_it(stage, alpha, &build, wearing.label).await?;
        let node = wear_by_its_pie(alpha, &build, prim_id, wearing.slices).await?;
        match wearing.point {
            Some(point) if node.attachment_point != Some(point) => {
                return Err(format!(
                    "{}: worn on point {:?}, not {point}",
                    wearing.label, node.attachment_point
                )
                .into());
            }
            Some(_point) => {}
            None => tracing::info!(point = ?node.attachment_point, "Wear chose its point"),
        }
        take_off_from_the_worn_tab(stage, alpha, &name, prim_id).await
    }

    /// Open the Worn tab's menu on `name` and wait for its Detach to be greyed
    /// (an RLV lock holds the attachment on), then close the menu and the
    /// inventory again.
    pub(crate) async fn detach_is_greyed_on_the_worn_tab(
        alpha: &Viewer,
        name: &str,
    ) -> Result<(), BodyError> {
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            alpha.press("Ctrl+I").await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _searched = search.fill(name).await?;
        let worn_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-worn"));
        let _tab = worn_tab.click().await?;
        let every_row = inventory.get(Locator::role(Role::TreeItem));
        tab_settles_with(&every_row, name).await?;
        let listed = inventory
            .get(Locator::role(Role::TreeItem).named(name))
            .nth(0)
            .timeout(WAIT);
        let _listed = alpha.expect(&listed).timeout(WAIT).to_be_visible().await?;
        let _menu = listed.right_click().await?;
        let detach = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-detach-from-yourself"))
            .timeout(WAIT);
        let greyed = alpha.expect(&detach).timeout(WAIT).to_be_disabled().await;
        alpha.press("Escape").await?;
        let all_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-everything"));
        let _tab = all_tab.click().await?;
        let _closed = inventory.button_key("floater-chrome-close").click().await?;
        let _greyed = greyed?;
        Ok(())
    }

    /// Take the worn prim `prim_id`, named `name`, off from the inventory's
    /// Worn tab, once the tab lists it under a folder, and wait for it to
    /// leave the avatar and the tab. On a live grid its item is then deleted.
    pub(crate) async fn take_off_from_the_worn_tab(
        stage: &Stage,
        alpha: &Viewer,
        name: &str,
        prim_id: sl_proto::Uuid,
    ) -> Result<(), BodyError> {
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            alpha.press("Ctrl+I").await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        let search = inventory.test_id("inventory:search").role(Role::Textbox);
        let _searched = search.fill(name).await?;
        let worn_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-worn"));
        let all_tab = inventory.get(Locator::role(Role::Tab).name_key("inventory-tab-everything"));
        let _tab = worn_tab.click().await?;
        let rows = inventory.get(Locator::role(Role::TreeItem).named(name));
        let every_row = inventory.get(Locator::role(Role::TreeItem));
        tab_settles_with(&every_row, name).await?;
        // The item, or its Current Outfit link where the tab lists one
        // (OpenSim's): either takes it off.
        let listed = inventory
            .get(Locator::role(Role::TreeItem).named(name))
            .nth(0)
            .timeout(WAIT);
        let _listed = alpha.expect(&listed).timeout(WAIT).to_be_visible().await?;
        let _menu = listed.right_click().await?;
        let _off = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-detach-from-yourself"))
            .timeout(WAIT)
            .click()
            .await?;
        let off = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(SETTLE);
        let _detached = alpha
            .expect_world(&off)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        let _unlisted = alpha.expect(&listed).timeout(WAIT).to_be_hidden().await?;
        let _tab = all_tab.click().await?;
        if stage.on_grid() != Grid::Fake {
            // Taking it off drops its Current Outfit link: then the item is
            // the one row of its name.
            let unlinked = tokio::time::timeout(WAIT, async {
                while rows.count().await.unwrap_or(0) != 1 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            if unlinked.is_err() {
                return Err(format!(
                    "{name:?} is not one row after it was taken off: {:?}",
                    rows_of(&every_row).await?
                )
                .into());
            }
            let item = rows.clone().timeout(WAIT);
            let _menu = item.right_click().await?;
            let _deleted = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-delete"))
                .timeout(WAIT)
                .click()
                .await?;
        }
        let _cleared = search.fill("").await?;
        // Out of the search field, whose focus would take the next rez's
        // Ctrl+B as text, and the window closed.
        alpha.press("Escape").await?;
        alpha.press("Ctrl+I").await?;
        let _closed = alpha
            .expect(&inventory)
            .timeout(WAIT)
            .to_be_hidden()
            .await?;
        Ok(())
    }

    /// Wear three prims from their pies, one each by Wear, Attach ▸ Head ▸
    /// Skull and Attach HUD ▸ Center 2, and take each off again.
    async fn a_prim_is_worn_from_its_pie(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        for wearing in &WEARINGS {
            wear_one(stage, alpha, wearing).await?;
        }
        Ok(())
    }

    /// The object pie's slices that wear a prim on the HUD's Center 2.
    const ON_THE_HUD: &[&str] = &[
        "pie-object-more",
        "pie-object-attach-hud",
        "pie-object-center-2",
    ];

    /// Rez a prim, name it `label`, and wear it by its pie's `slices`; its id.
    async fn put_on(
        stage: &Stage,
        alpha: &Viewer,
        label: &str,
        slices: &[&str],
    ) -> Result<sl_proto::Uuid, BodyError> {
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let prim_id = the_selected_prim(alpha).await?;
        let _name = name_it(stage, alpha, &build, label).await?;
        let _worn = wear_by_its_pie(alpha, &build, prim_id, slices).await?;
        Ok(prim_id)
    }

    /// Wait until the prim `prim_id` has left the avatar.
    async fn taken_off(alpha: &Viewer, prim_id: sl_proto::Uuid) -> Result<(), BodyError> {
        let off = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(SETTLE);
        let _detached = alpha
            .expect_world(&off)
            .timeout(SETTLE)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// **Take Off's Detach entries**: the menu bar's HUD ▸ Center 2 takes off
    /// the HUD there and leaves what is on the skull on, the own avatar's pie
    /// takes that off by its point, and Detach All takes off both.
    #[sl_e2e::stage_test]
    fn take_off_detaches_a_point_and_everything() -> Result<(), TestError> {
        StageBuilder::new("take_off_detach")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                arrived(alpha).await?;
                let take_off = ["menu-bar-avatar", "menu-bar-take-off"];
                let skull = put_on(stage, alpha, "First On The Skull", ON_THE_SKULL).await?;
                let hud = put_on(stage, alpha, "First On The HUD", ON_THE_HUD).await?;

                let mut path = take_off.to_vec();
                path.extend(["menu-bar-detach-hud", "menu-bar-detach-center-2"]);
                let _picked = alpha.menu_path(&path).await?;
                taken_off(alpha, hud).await?;
                let _still_on = worn(alpha, skull).await?;

                pie(
                    alpha,
                    &alpha.world().me().timeout(WAIT),
                    &[
                        "pie-avatar-take-off",
                        "pie-avatar-detach",
                        "pie-object-head",
                        "pie-object-skull",
                    ],
                )
                .await?;
                taken_off(alpha, skull).await?;

                let skull = put_on(stage, alpha, "Second On The Skull", ON_THE_SKULL).await?;
                let hud = put_on(stage, alpha, "Second On The HUD", ON_THE_HUD).await?;
                let mut path = take_off.to_vec();
                path.push("menu-bar-detach-all");
                let _picked = alpha.menu_path(&path).await?;
                taken_off(alpha, skull).await?;
                taken_off(alpha, hud).await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **Wearing from the object pie on the fake grid**: Wear, a body point
    /// and a HUD point each put the prim on the avatar.
    #[sl_e2e::stage_test]
    fn a_prim_is_worn_from_its_pie_on_the_fake_grid() -> Result<(), TestError> {
        StageBuilder::new("wear")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .run(async |stage: &Stage| a_prim_is_worn_from_its_pie(stage).await)?;
        Ok(())
    }

    /// **The same, live** (`SL_E2E_GRID=opensim|aditi`, where the avatar
    /// stands on land it may build on). Each prim's item ends in the Trash.
    #[sl_e2e::stage_test]
    fn a_prim_is_worn_from_its_pie_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("wear_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own answer to an ObjectAttach from the object pie",
            ))
            .run(async |stage: &Stage| a_prim_is_worn_from_its_pie(stage).await)?;
        Ok(())
    }
}
