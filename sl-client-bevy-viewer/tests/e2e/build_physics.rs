//! End-to-end tests of the Build window's Features-tab physics block
//! ([[viewer-build-physics-params]]): the physics shape type and the
//! gravity, friction, density and bounciness of a prim the avatar rezzed,
//! set from the window and read back from the grid's own record.
//!
//! Each edit goes out as an `ObjectFlagUpdate` with an `ExtraPhysics` block;
//! a fresh selection asks the grid for the prim's physics again
//! (`ObjectPhysicsProperties`), so what the window shows after it is what
//! the grid holds.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{Locator, Probe, Role, WorldLocator};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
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

    /// The values the stage gives the prim, each inside the range both grids
    /// accept, and the text each field shows for it.
    const EDITS: [(&str, &str, &str); 4] = [
        ("build-physics-gravity:field", "0.5", "0.50"),
        ("build-physics-friction:field", "0.25", "0.25"),
        ("build-physics-density:field", "500", "500.0"),
        ("build-physics-restitution:field", "0.75", "0.75"),
    ];

    /// Show the Features tab of `build`.
    async fn features(build: &UiLocator) -> Result<(), BodyError> {
        let _features = build
            .get(Locator::role(Role::Tab).name_key("build-tab-features"))
            .click()
            .await?;
        Ok(())
    }

    /// Deselect everything and select the prim `prim_id` again, so the window
    /// reads the physics record the grid answers the select with, and show
    /// the Features tab.
    async fn reselect(
        alpha: &Viewer,
        build: &UiLocator,
        prim_id: sl_proto::Uuid,
    ) -> Result<(), BodyError> {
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
        features(build).await
    }

    /// Rez a prim and set its physics from the Features tab:
    ///
    /// - the block is open once the grid's record of the prim is in, and a
    ///   fresh prim's shape type is Prim;
    /// - each of the four spinners takes a value committed with Enter;
    /// - Convex Hull is picked from the shape combo;
    /// - a fresh selection reads all five back from the grid.
    ///
    /// On a live grid the prim is then deleted, however the checks went.
    async fn the_features_tab_sets_a_prims_physics(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        arrived(alpha).await?;
        let (build, _spot) = rez_a_prim(stage, alpha).await?;
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let prim_id = prim.full_id;
        let checked = set_and_read_back(alpha, &build, prim_id).await;
        if stage.on_grid() != Grid::Fake {
            let this_prim = alpha.world().locator(WorldLocator::full_id(prim_id));
            pie(alpha, &this_prim, &DELETE).await?;
            let _gone = alpha
                .expect_world(&this_prim)
                .timeout(SETTLE)
                .to_be_detached()
                .await?;
        }
        checked
    }

    /// The edits and their read-back of
    /// [`the_features_tab_sets_a_prims_physics`].
    async fn set_and_read_back(
        alpha: &Viewer,
        build: &UiLocator,
        prim_id: sl_proto::Uuid,
    ) -> Result<(), BodyError> {
        features(build).await?;
        let shape = build.test_id("build-physics-shape:combo");
        let _record_in = alpha.expect(&shape).timeout(WAIT).to_be_enabled().await?;
        let _prim = alpha
            .expect(&shape)
            .timeout(WAIT)
            .to_have_text("Prim")
            .await?;
        for (field, typed, _shown) in EDITS {
            let field = build.test_id(field);
            let _open = alpha.expect(&field).timeout(WAIT).to_be_enabled().await?;
            let _typed = field.fill(typed).await?;
            alpha.press("Enter").await?;
        }
        let _convex = shape
            .select_option(Locator::role(Role::ListItem).name_key("build-physics-shape-convex"))
            .await?;
        let _picked = alpha
            .expect(&shape)
            .timeout(WAIT)
            .to_have_text("Convex Hull")
            .await?;

        reselect(alpha, build, prim_id).await?;
        let _held_shape = alpha
            .expect(&shape)
            .timeout(WAIT)
            .to_have_text("Convex Hull")
            .await?;
        for (field, _typed, shown) in EDITS {
            let _held = alpha
                .expect(&build.test_id(field))
                .timeout(WAIT)
                .to_have_text(shown)
                .await?;
        }
        Ok(())
    }

    /// **The Features tab's physics block on the fake grid**: the edits come
    /// back from the grid's record of the prim.
    #[sl_e2e::stage_test]
    fn the_features_tab_sets_a_prims_physics_on_the_fake_grid() -> Result<(), TestError> {
        StageBuilder::new("build_physics")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .run(async |stage: &Stage| the_features_tab_sets_a_prims_physics(stage).await)?;
        Ok(())
    }

    /// **The same, live** (`SL_E2E_GRID=opensim|aditi`, where the avatar
    /// stands on land it may build on).
    #[sl_e2e::stage_test]
    fn the_features_tab_sets_a_prims_physics_on_a_live_grid() -> Result<(), TestError> {
        StageBuilder::new("build_physics_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid(
                "a grid's own answer to a physics shape type and material edit",
            ))
            .run(async |stage: &Stage| the_features_tab_sets_a_prims_physics(stage).await)?;
        Ok(())
    }
}
