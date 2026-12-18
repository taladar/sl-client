//! End-to-end tests for About Land's Objects tab acting on the parcel's
//! objects ([[viewer-about-land-objects-return]]): **Show** highlights a
//! class of them (`ParcelSelectObjects`, answered with `ForceObjectSelect`),
//! **Return…** sends them back after the reference's confirmation
//! (`ParcelReturnObjects`), and the autoreturn time is set from its field
//! (`ParcelSetOtherCleanTime`) and read back from the grid's record.
//!
//! The parcel's owner rezzes a prim on its land. The Objects tab counts it
//! among the owner's objects; Show lights it up, and the highlight is gone
//! once the window closes; an autoreturn time typed into the field is what a
//! window opened again reads, and the field is put back to the time found;
//! Return… on the owner's objects raises `ReturnObjectsOwnedBySelf`, and OK
//! takes the prim out of the world with the `OwnedObjectsReturned` notice.
//!
//! On the fake grid, whose stock parcel is handed to the viewer first, and on
//! the local OpenSim (`SL_E2E_GRID=opensim`, nextest's `live-opensim`
//! profile, which hands it the `estate-owner` avatar, who owns every region's
//! land). The live run works in `East Region`, where the estate owner owns
//! nothing else, since a return of the owner's objects takes all of them:
//! a run that finds anything of the owner's there already stops before
//! returning. It leaves the autoreturn time as it found it and the prim
//! deleted, however the checks went.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_automation_proto::{Locator, NodeState, Role, WorldLocator};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::scenario::STOCK_PARCEL_LOCAL_ID;
    use sl_proto::{OwnerKey, Uuid};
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

    /// Where the live run works: a region whose land the estate owner owns
    /// and where it owns no object.
    const LIVE_SPOT: (&str, [u16; 3]) = ("East Region", [40, 40, 30]);

    /// The name of the prim the stage returns (with the run's stamp).
    const RETURNED: &str = "Land Return";

    /// The autoreturn time the stage sets, in minutes: long enough that
    /// nothing on the live region is returned while it holds.
    const AUTORETURN: &str = "720";

    /// The open About Land window: its test id is keyed by the parcel, and
    /// there is one.
    async fn about_land_window(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let windows = alpha
                .ui()
                .locator(Locator::role(Role::Window))
                .nodes()
                .await?;
            if let Some(test_id) = windows
                .into_iter()
                .filter_map(|node| node.test_id)
                .find(|test_id| test_id.starts_with("floater:about-land#"))
            {
                return Ok(alpha.ui().test_id(&test_id));
            }
            if started.elapsed() >= WAIT {
                return Err("no About Land window opened".into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Open About Land from the World menu, on its Objects tab.
    async fn objects_tab(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        let _opened = alpha
            .menu_path(&["menu-bar-world", "menu-bar-about-land"])
            .await?;
        let window = about_land_window(alpha).await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-land-tab-objects"))
            .click()
            .await?;
        Ok(window)
    }

    /// One of the Objects tab's own buttons.
    fn button(window: &UiLocator, id: &str) -> UiLocator {
        window.test_id(&format!("about-land-button:{id}"))
    }

    /// The autoreturn field.
    fn autoreturn(window: &UiLocator) -> UiLocator {
        window.test_id("about-land-autoreturn-field:field")
    }

    /// Wait until the viewer's highlight holds `prim` (or, `lit` false, holds
    /// nothing).
    async fn until_highlighted(alpha: &Viewer, prim: Uuid, lit: bool) -> Result<(), BodyError> {
        let started = tokio::time::Instant::now();
        loop {
            let highlights = alpha.highlights().await?;
            let holds = highlights.iter().any(|object| object.full_id == prim);
            if (lit && holds) || (!lit && highlights.is_empty()) {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!(
                    "the highlight is {highlights:?}, waiting for {prim} to be {}",
                    if lit { "in it" } else { "gone" }
                )
                .into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Type `minutes` into the window's autoreturn field and commit it.
    async fn set_autoreturn(window: &UiLocator, minutes: &str) -> Result<(), BodyError> {
        let field = autoreturn(window);
        let _typed = field.fill(minutes).await?;
        field.press("Enter").await?;
        Ok(())
    }

    /// The autoreturn time a freshly opened window reads off the grid.
    async fn autoreturn_read_back(alpha: &Viewer, wanted: &str) -> Result<(), BodyError> {
        let window = objects_tab(alpha).await?;
        let _read = alpha
            .expect(&autoreturn(&window))
            .timeout(WAIT)
            .to_have_text(wanted)
            .await?;
        estate::close_window(alpha, &window).await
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

    /// The checks, on the prim `prim` the parcel's owner just rezzed: Show,
    /// the autoreturn time (`found` is the parcel's, put back at the end) and
    /// Return…. `restored` says whether the time was put back.
    async fn show_set_and_return(
        stage: &Stage,
        alpha: &Viewer,
        (prim_id, prim): (Uuid, &WorldHandle),
        found: &str,
        restored: &mut bool,
    ) -> Result<(), BodyError> {
        let window = objects_tab(alpha).await?;
        let show = button(&window, "show-owner");
        let _counted = alpha.expect(&show).timeout(WAIT).to_be_enabled().await?;
        // The Teleport button opens on a landing point: the fake parcel has
        // one, the local OpenSim's none.
        let teleport = window.test_id("about-land-button:landing-teleport");
        if stage.on_grid() == Grid::Fake {
            let _open = alpha
                .expect(&teleport)
                .timeout(WAIT)
                .to_be_enabled()
                .await?;
        } else {
            let _greyed = alpha
                .expect(&teleport)
                .timeout(WAIT)
                .to_be_disabled()
                .await?;
        }

        let _shown = show.click().await?;
        until_highlighted(alpha, prim_id, true).await?;
        estate::close_window(alpha, &window).await?;
        until_highlighted(alpha, prim_id, false).await?;

        let window = objects_tab(alpha).await?;
        let _editable = alpha
            .expect(&autoreturn(&window))
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        set_autoreturn(&window, AUTORETURN).await?;
        *restored = false;
        estate::close_window(alpha, &window).await?;
        autoreturn_read_back(alpha, AUTORETURN).await?;
        let window = objects_tab(alpha).await?;
        set_autoreturn(&window, found).await?;
        estate::close_window(alpha, &window).await?;
        autoreturn_read_back(alpha, found).await?;
        *restored = true;

        let window = objects_tab(alpha).await?;
        let return_owner = button(&window, "return-owner");
        let _counted = alpha
            .expect(&return_owner)
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        let _asked = return_owner.click().await?;
        let _confirm = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show("ReturnObjectsOwnedBySelf")
            .await?;
        until_highlighted(alpha, prim_id, true).await?;
        let _ok = alpha.ui().test_id("toast-button:OK").click().await?;
        let _told = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show("OwnedObjectsReturned")
            .await?;
        let _returned = alpha
            .expect_world(prim)
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        estate::close_window(alpha, &window).await
    }

    /// **Showing and returning the owner's objects, and the autoreturn time**:
    /// the parcel's owner rezzes a prim, Show highlights it until the window
    /// closes, an autoreturn time set from the field is read back and put back,
    /// and Return… with OK sends the prim back. The prim is deleted, and the
    /// time put back, however the checks went.
    async fn the_owner_shows_and_returns_its_objects(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        objects::arrived(alpha).await?;
        if stage.on_grid() == Grid::Fake {
            hand_alpha_the_parcel(stage).await?;
        } else {
            sit::teleport_to(alpha, LIVE_SPOT).await?;
        }
        // The field opens once the window knows the parcel and the agent's
        // rights on it; Show on the owner's objects is then open only if the
        // owner has some there already.
        let window = objects_tab(alpha).await?;
        let _known = alpha
            .expect(&autoreturn(&window))
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        let found = autoreturn(&window).text().await?.unwrap_or_default();
        if !button(&window, "show-owner")
            .node()
            .await?
            .has_state(NodeState::Disabled)
        {
            return Err(
                "the owner already has objects on the parcel, which a return of the owner's \
                 objects would take too"
                    .into(),
            );
        }
        estate::close_window(alpha, &window).await?;

        let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
        let prim_id = objects::the_selected_prim(alpha).await?;
        let prim = alpha
            .world()
            .locator(WorldLocator::full_id(prim_id))
            .timeout(WAIT);
        let mut restored = true;
        let checked: Result<(), BodyError> = async {
            let _named = objects::name_it(stage, alpha, &build, RETURNED).await?;
            if build.is_visible().await? {
                estate::close_window(alpha, &build).await?;
            }
            show_set_and_return(stage, alpha, (prim_id, &prim), &found, &mut restored).await
        }
        .await;

        let cleaned: Result<(), BodyError> = async {
            close_about_land(alpha).await?;
            if build.is_visible().await? {
                estate::close_window(alpha, &build).await?;
            }
            if !restored {
                let window = objects_tab(alpha).await?;
                set_autoreturn(&window, &found).await?;
                estate::close_window(alpha, &window).await?;
            }
            delete_if_standing(alpha, &prim).await
        }
        .await;
        match (checked, cleaned) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(failure), Ok(())) => Err(failure),
            (Ok(()), Err(undo)) => Err(format!("cleaning up: {undo}").into()),
            (Err(failure), Err(undo)) => {
                Err(format!("{failure} (and cleaning up failed: {undo})").into())
            }
        }
    }

    /// Close every About Land window left open, as a failed check may leave
    /// one over the prim the clean-up has to click.
    async fn close_about_land(alpha: &Viewer) -> Result<(), BodyError> {
        let windows = alpha
            .ui()
            .locator(Locator::role(Role::Window))
            .nodes()
            .await?;
        for test_id in windows
            .into_iter()
            .filter_map(|node| node.test_id)
            .filter(|test_id| test_id.starts_with("floater:about-land#"))
        {
            estate::close_window(alpha, &alpha.ui().test_id(&test_id)).await?;
        }
        Ok(())
    }

    /// Make Alpha the fake stock parcel's owner, and tell it so.
    async fn hand_alpha_the_parcel(stage: &Stage) -> Result<(), BodyError> {
        let owner = stage.agent_id("Alpha")?;
        let agent = stage.agent("Alpha").await?;
        let now = agent.now();
        agent
            .with_world(|world, sim| {
                let parcel = world
                    .parcel_mut(STOCK_PARCEL_LOCAL_ID)
                    .ok_or_else(|| "the stock parcel is missing".to_owned())?;
                parcel.owner = OwnerKey::Agent(owner);
                let record = parcel.clone();
                sim.send_parcel_properties(&record, now)
                    .map_err(|error| format!("telling Alpha it owns the parcel: {error}"))
            })
            .await?;
        Ok(())
    }

    /// **The owner's objects shown and returned, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_parcel_owner_shows_and_returns_its_objects() -> Result<(), TestError> {
        StageBuilder::new("land_objects")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::GridControl)
            .run(the_owner_shows_and_returns_its_objects)?;
        Ok(())
    }

    /// **The owner's objects shown and returned, on the local OpenSim**, in
    /// `East Region`.
    #[sl_e2e::stage_test]
    fn a_live_parcel_owner_shows_and_returns_its_objects() -> Result<(), TestError> {
        StageBuilder::new("land_objects_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("land the avatar owns"))
            .needs(Need::OpenSim("the estate owner's login"))
            .run(the_owner_shows_and_returns_its_objects)?;
        Ok(())
    }
}
