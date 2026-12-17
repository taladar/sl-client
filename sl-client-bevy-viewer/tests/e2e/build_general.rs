//! End-to-end tests of the Build window's commerce and behaviour controls
//! ([[viewer-build-general-sale-clickaction]]): the General tab's **Click
//! to:** combo, **For Sale** with its type, price and **Apply**, and **Show in
//! search**, and the Object tab's **Locked**, worked on a prim the avatar
//! rezzed, against what the grid comes to hold.
//!
//! On the fake grid the grid's own record is read after each step; on a live
//! one the window is read back from a fresh selection, which asks the grid for
//! the record again.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{Locator, Probe, Role, WorldLocator};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::ImitatedGrid;
    use sl_proto::{ClickAction, Permissions, RegionLocalObjectId, SaleType, prim_flags};
    use sl_viewer_driver::{UiLocator, Viewer};

    use crate::objects::test::{DELETE, arrived, pie, rez_a_prim};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a deleted prim may take to leave the world.
    const SETTLE: Duration = Duration::from_secs(120);

    /// The price the stage puts on the prim.
    const PRICE: u64 = 25;

    /// What the fake grid holds of the prim: its sale, its click action,
    /// whether it is listed in search, and whether its owner may move it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Held {
        /// How it is sold.
        sale_type: SaleType,
        /// At what price, while it is for sale.
        price: Option<u64>,
        /// Its click action.
        click_action: ClickAction,
        /// Whether it is listed in search.
        listed: bool,
        /// Whether its owner mask has move.
        owner_moves: bool,
    }

    /// What the fake grid holds of the prim `local_id`.
    async fn held(stage: &Stage, local_id: u32) -> Result<Held, BodyError> {
        stage
            .agent("Alpha")
            .await?
            .with_world(|world, _sim| {
                let id = RegionLocalObjectId(local_id);
                // The record as the grid would answer a select with it: a prim
                // nobody edited has none stored, and is given the defaults.
                let properties = world.properties_of(id)?;
                let object = world.objects.get(id)?;
                Some(Held {
                    sale_type: SaleType::from_code(properties.sale_type),
                    price: properties.sale_price.as_ref().map(|price| price.0),
                    click_action: ClickAction::from_code(object.click_action),
                    listed: object.update_flags & prim_flags::INCLUDE_IN_SEARCH != 0,
                    owner_moves: properties.permissions.owner.contains(Permissions::MOVE),
                })
            })
            .await
            .ok_or_else(|| "the grid holds no such prim, or no record of it".into())
    }

    /// On the fake grid, wait until the grid holds what `wanted` says of the
    /// prim `local_id`; elsewhere there is no grid to read, and the window is
    /// read back instead.
    async fn grid_holds(
        stage: &Stage,
        local_id: u32,
        wanted: impl Fn(&Held) -> bool,
        what: &str,
    ) -> Result<(), BodyError> {
        if stage.on_grid() != Grid::Fake {
            return Ok(());
        }
        let started = tokio::time::Instant::now();
        loop {
            let now = held(stage, local_id).await?;
            if wanted(&now) {
                return Ok(());
            }
            if started.elapsed() > WAIT {
                return Err(format!("{what}: the grid holds {now:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The commerce controls of the Build window `build`.
    struct Controls {
        /// For Sale.
        for_sale: UiLocator,
        /// The sale type.
        sale_type: UiLocator,
        /// The price.
        price: UiLocator,
        /// Apply.
        apply: UiLocator,
        /// The click action.
        click: UiLocator,
        /// Show in search.
        search: UiLocator,
    }

    impl Controls {
        /// The controls of `build`.
        fn of(build: &UiLocator) -> Self {
            Self {
                for_sale: build.test_id("build-for-sale:checkbox"),
                sale_type: build.test_id("build-sale-type:combo"),
                price: build.test_id("build-sale-price:field"),
                apply: build.test_id("build-sale-apply"),
                click: build.test_id("build-click-action:combo"),
                search: build.test_id("build-include-in-search:checkbox"),
            }
        }
    }

    /// Deselect everything — Escape takes the focus out of a field, a second
    /// the selection — and select the prim `prim_id` again, so the window
    /// reads the record the grid answers the select with.
    async fn reselect(alpha: &Viewer, prim_id: sl_proto::Uuid) -> Result<(), BodyError> {
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        let _cleared = alpha
            .expect_state(Probe::Selection)
            .timeout(WAIT)
            .to_equal(json!([]))
            .await?;
        let _reselected = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT)
            .select()
            .await?;
        Ok(())
    }

    /// Rez a prim and work its commerce controls, reading after each step what
    /// the grid holds:
    ///
    /// - ticking For Sale opens the sale type and Apply and sends nothing;
    ///   Apply puts the prim on sale as its contents, and its Touch click
    ///   action becomes Buy;
    /// - a price committed while it is on sale is applied at once;
    /// - unticking For Sale takes it off sale, and Buy becomes Touch again;
    /// - Sit is set from the combo, and Buy on a prim not for sale is refused
    ///   with `CantSetBuyObject`, leaving Sit;
    /// - Show in search lists the prim and unlists it again;
    /// - Locked takes move off the owner mask, which both grids let an owner
    ///   do, and a fresh selection reads it back; unticked, move is back.
    ///
    /// On a live grid the prim is then deleted.
    async fn the_general_tab_sells_lists_and_locks_a_prim(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let controls = Controls::of(&build);
        // The record has to be in for the sale to be the owner's to set.
        let _owned = alpha
            .expect(&controls.for_sale)
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let (prim_id, local_id) = (prim.full_id, prim.local_id);

        // A fresh prim is not for sale, and touched.
        let _unticked = alpha.expect(&controls.for_sale).to_be_unchecked().await?;
        let _shut = alpha.expect(&controls.sale_type).to_be_disabled().await?;
        let _idle = alpha.expect(&controls.apply).to_be_disabled().await?;
        let _touch = alpha
            .expect(&controls.click)
            .to_have_text("Touch (default)")
            .await?;

        // Ticking opens the type and Apply, and sends nothing.
        controls.for_sale.check().await?;
        let _type_open = alpha
            .expect(&controls.sale_type)
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        let _apply_lit = alpha.expect(&controls.apply).to_be_enabled().await?;
        grid_holds(
            stage,
            local_id,
            |held| held.sale_type == SaleType::NotForSale,
            "a tick before Apply",
        )
        .await?;
        let _contents = controls
            .sale_type
            .select_option(Locator::role(Role::ListItem).name_key("build-sale-contents"))
            .await?;
        let _applied = controls.apply.click().await?;
        let _apply_out = alpha
            .expect(&controls.apply)
            .timeout(WAIT)
            .to_be_disabled()
            .await?;
        grid_holds(
            stage,
            local_id,
            |held| held.sale_type == SaleType::Contents && held.click_action == ClickAction::Buy,
            "Apply",
        )
        .await?;
        let _buy = alpha
            .expect(&controls.click)
            .timeout(WAIT)
            .to_have_text("Buy object")
            .await?;

        // A price committed while on sale goes at once.
        let _typed = controls.price.fill(&PRICE.to_string()).await?;
        alpha.press("Enter").await?;
        grid_holds(
            stage,
            local_id,
            |held| held.sale_type == SaleType::Contents && held.price == Some(PRICE),
            "a committed price",
        )
        .await?;
        reselect(alpha, prim_id).await?;
        let _still_on_sale = alpha
            .expect(&controls.for_sale)
            .timeout(WAIT)
            .to_be_checked()
            .await?;
        let _kind = alpha
            .expect(&controls.sale_type)
            .timeout(WAIT)
            .to_have_text("Contents")
            .await?;
        let _priced = alpha
            .expect(&controls.price)
            .timeout(WAIT)
            .to_have_text(&PRICE.to_string())
            .await?;

        // Off sale at once, and Buy back to Touch.
        controls.for_sale.uncheck().await?;
        grid_holds(
            stage,
            local_id,
            |held| {
                held.sale_type == SaleType::NotForSale && held.click_action == ClickAction::Touch
            },
            "For Sale unticked",
        )
        .await?;
        let _touch_again = alpha
            .expect(&controls.click)
            .timeout(WAIT)
            .to_have_text("Touch (default)")
            .await?;

        // Sit, and Buy refused on a prim not for sale.
        let _sit = controls
            .click
            .select_option(Locator::role(Role::ListItem).name_key("build-click-sit"))
            .await?;
        grid_holds(
            stage,
            local_id,
            |held| held.click_action == ClickAction::Sit,
            "Sit picked",
        )
        .await?;
        let _buy_picked = controls
            .click
            .select_option(Locator::role(Role::ListItem).name_key("build-click-buy"))
            .await?;
        let _refused = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show("CantSetBuyObject")
            .await?;
        let _ok = alpha.ui().test_id("toast-button:OK").click().await?;
        let _kept = alpha
            .expect(&controls.click)
            .timeout(WAIT)
            .to_have_text("Sit on object")
            .await?;
        grid_holds(
            stage,
            local_id,
            |held| held.click_action == ClickAction::Sit,
            "Buy refused",
        )
        .await?;

        // Listed, and unlisted again.
        let listed = controls
            .search
            .node()
            .await?
            .has_state(sl_automation_proto::NodeState::Checked);
        for list in [!listed, listed] {
            if list {
                controls.search.check().await?;
            } else {
                controls.search.uncheck().await?;
            }
            grid_holds(
                stage,
                local_id,
                |held| held.listed == list,
                if list { "listed" } else { "unlisted" },
            )
            .await?;
        }

        // Locked, then unlocked.
        let _object = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        let locked = build.test_id("build-flag-locked:checkbox");
        let _lockable = alpha.expect(&locked).timeout(WAIT).to_be_enabled().await?;
        locked.check().await?;
        grid_holds(stage, local_id, |held| !held.owner_moves, "Locked").await?;
        // A fresh selection reads the lock back from the grid's record.
        reselect(alpha, prim_id).await?;
        let _object_again = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        let _held_locked = alpha.expect(&locked).timeout(WAIT).to_be_checked().await?;
        locked.uncheck().await?;
        grid_holds(stage, local_id, |held| held.owner_moves, "unlocked").await?;
        reselect(alpha, prim_id).await?;
        let _object_once_more = build
            .get(Locator::role(Role::Tab).name_key("build-tab-object"))
            .click()
            .await?;
        let _unlocked = alpha
            .expect(&locked)
            .timeout(WAIT)
            .to_be_unchecked()
            .await?;

        if stage.on_grid() != Grid::Fake {
            let this_prim = alpha.world().locator(WorldLocator::full_id(prim_id));
            pie(alpha, &this_prim, &DELETE).await?;
            let _gone = alpha
                .expect_world(&this_prim)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
        }
        Ok(())
    }

    /// **The General tab's sale, click action and search, and the Object
    /// tab's lock, on each fake flavour**: each control comes to be held by
    /// the grid as the reference's rules say, whether the grid answers a
    /// click action and the search flag with an update (Second Life) or in
    /// silence (OpenSim).
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_general_tab_sells_lists_and_locks_a_prim_on_each_fake_flavour(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        StageBuilder::new(sl_e2e::flavoured("general_commerce", flavour))
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| the_general_tab_sells_lists_and_locks_a_prim(stage).await)?;
        Ok(())
    }

    /// **The same, live** (`SL_E2E_GRID=opensim|aditi`, where the avatar
    /// stands on land it may build on).
    #[sl_e2e::stage_test]
    fn the_general_tab_sells_lists_and_locks_a_prim_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("general_commerce_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own answer to a sale, a click action, the search flag and a lock",
            ))
            .run(async |stage: &Stage| the_general_tab_sells_lists_and_locks_a_prim(stage).await)?;
        Ok(())
    }
}
