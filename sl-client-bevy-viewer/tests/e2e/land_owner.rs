//! End-to-end tests for what the owner of a region does to its land, through
//! the automation driver alone ([[test-e2e-live-opensim-estate-owner]]):
//!
//! - the ground: About Region's Terrain tab downloads the region's RAW
//!   heightmap and bakes the ground; the Land tool's Raise, applied to a
//!   rectangle dragged out on the ground, lifts the ground the viewer has
//!   there, and Revert puts it back to the baked ground; raised again, the
//!   RAW uploaded back puts it back as well;
//! - the parcels: a rectangle dragged out on the ground and subdivided is a
//!   parcel of its own, and joined with its neighbour is part of one parcel
//!   again.
//!
//! Each runs on the fake grid, whose estate owner the viewer is, and on the
//! local OpenSim (`SL_E2E_GRID=opensim`, nextest's `live-opensim` profile,
//! which hands it the `estate-owner` avatar), where the estate owner owns
//! every region's land. Only the viewer's own state is read, so both grids
//! are held to the same thing. The OpenSim run leaves the ground as it found
//! it, and the parcels joined again.

#[cfg(test)]
mod test {
    use core::time::Duration;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::{Locator, Probe, Role};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_proto::Uuid;
    use sl_viewer_driver::{UiLocator, Viewer};

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long one read of the ground's height may take: shorter than
    /// [`WAIT`], so a read that never answers fails with the viewer's own
    /// account of what it waited on rather than the outer wait's timeout.
    const PROBE_WAIT: Duration = Duration::from_secs(20);

    /// How often a wait on the viewer's state looks again.
    const POLL: Duration = Duration::from_millis(500);

    /// The parcel grid's step, metres: a land selection snaps to it.
    const STEP: f32 = 4.0;

    /// How far ahead of the avatar the worked land starts, metres.
    const AHEAD: f32 = 6.0;

    /// The side of the worked square, metres: two grid steps.
    const SIDE: f32 = 8.0;

    /// How far the ground may sit from the height it should be at, metres:
    /// the codec quantizes a patch's heights.
    const HEIGHT_SLOP: f32 = 0.1;

    /// How far Raise must lift the ground before it counts as lifted, metres:
    /// two presses of Apply at the default strength (0.25 m each).
    const LIFT: f32 = 0.4;

    /// How many times Apply is pressed to lift the ground [`LIFT`].
    const RAISES: usize = 2;

    /// The Build window's floater id.
    const BUILD_WINDOW: &str = "build-tools";

    /// The Region / Estate window's menu path.
    const REGION_ESTATE: [&str; 2] = ["menu-bar-world", "menu-bar-region-estate"];

    /// The square of land a test works on, beside its avatar, on the parcel
    /// grid, in the region it stands in.
    #[derive(Debug, Clone)]
    struct Site {
        /// The region's name.
        region: String,
        /// The region's id, which About Region's window is keyed by.
        region_id: Uuid,
        /// The square's west and south edges, metres.
        west: f32,
        /// The south edge.
        south: f32,
    }

    impl Site {
        /// The square's centre.
        fn centre(&self) -> (f32, f32) {
            (self.west + SIDE / 2.0, self.south + SIDE / 2.0)
        }

        /// A point inside the square, well clear of its edges.
        fn inside(&self) -> (f32, f32) {
            (self.west + 2.5, self.south + 2.5)
        }

        /// A point east of the square, in the strip a join takes in.
        fn beside(&self) -> (f32, f32) {
            (self.west + SIDE + 2.0, self.south + 2.5)
        }
    }

    /// Wait until `alpha` stands in a region, and pick the square of land
    /// ahead of it: the camera stands behind the avatar, so ahead is away
    /// from the camera, and the square is clear of the avatar's own body.
    async fn site(alpha: &Viewer) -> Result<Site, BodyError> {
        let _placed = alpha
            .expect_state(Probe::Agent)
            .at("/position")
            .timeout(WAIT)
            .to_be_present()
            .await?;
        let readout = alpha.agent().await?;
        let region = readout.region.ok_or("Alpha is in no region")?;
        let name = region.name.ok_or("Alpha's region has no name")?;
        let region_id = region.id.ok_or("Alpha's region has no id")?;
        let spot = readout.position.ok_or("Alpha has no position")?;
        let eye = readout.camera_eye.ok_or("Alpha has no camera")?;
        let (ahead_x, ahead_y) = (spot[0] - eye[0], spot[1] - eye[1]);
        let length = ahead_x.hypot(ahead_y).max(0.001);
        let reach = AHEAD + SIDE / 2.0;
        let centre_x = spot[0] + reach * ahead_x / length;
        let centre_y = spot[1] + reach * ahead_y / length;
        // On the grid, and inside the region with a step to spare.
        let corner = |centre: f32| {
            (((centre - SIDE / 2.0) / STEP).round() * STEP).clamp(STEP, 256.0 - SIDE - 2.0 * STEP)
        };
        Ok(Site {
            region: name,
            region_id,
            west: corner(centre_x),
            south: corner(centre_y),
        })
    }

    /// Open the Build window on the Land tool.
    async fn land_tool(alpha: &Viewer) -> Result<UiLocator, BodyError> {
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window(BUILD_WINDOW);
        let _open = alpha.expect(&build).timeout(WAIT).to_be_visible().await?;
        let _land = build
            .get(Locator::role(Role::Radio).name_key("build-tool-select-land"))
            .click()
            .await?;
        Ok(build)
    }

    /// Pick the Land tool's action `key` (`build-land-select`,
    /// `build-land-raise`, `build-land-revert`, …).
    async fn pick(alpha: &Viewer, build: &UiLocator, key: &str) -> Result<(), BodyError> {
        let radio = build.get(Locator::role(Role::Radio).name_key(key));
        let _shown = alpha.expect(&radio).timeout(WAIT).to_be_visible().await?;
        let _picked = radio.click().await?;
        let _checked = alpha.expect(&radio).timeout(WAIT).to_be_checked().await?;
        Ok(())
    }

    /// The Land panel's read-out: `Area: N m²`, and the parcel's name once
    /// the grid has answered for the selection.
    fn readout(build: &UiLocator) -> UiLocator {
        build.test_id("build-land:summary")
    }

    /// The area a read-out states, in m², and whether it names a parcel.
    fn read_area(text: &str) -> Option<(u32, bool)> {
        let (_label, rest) = text.split_once(':')?;
        let (number, rest) = rest.split_once("m²")?;
        let digits: String = number.chars().filter(char::is_ascii_digit).collect();
        Some((digits.parse().ok()?, rest.contains('—')))
    }

    /// Wait until the read-out states an area `wanted` accepts, with a
    /// parcel named; that area.
    async fn wait_for_area(
        build: &UiLocator,
        what: &str,
        wanted: impl Fn(u32) -> bool + Send + Sync,
    ) -> Result<u32, BodyError> {
        let summary = readout(build);
        let mut last = None;
        let found = tokio::time::timeout(WAIT, async {
            loop {
                let text = summary.text().await?;
                if let Some((area, true)) = text.as_deref().and_then(read_area)
                    && wanted(area)
                {
                    return Ok::<u32, BodyError>(area);
                }
                last = text;
                tokio::time::sleep(POLL).await;
            }
        })
        .await;
        match found {
            Ok(result) => result,
            Err(_elapsed) => Err(format!("{what}: the Land panel reads {last:?}").into()),
        }
    }

    /// Select the whole parcel at `point`, with a click, and wait until the
    /// read-out states its area, `wanted` accepting it; that area.
    async fn select_parcel_at(
        alpha: &Viewer,
        build: &UiLocator,
        site: &Site,
        point: (f32, f32),
        what: &str,
        wanted: impl Fn(u32) -> bool + Send + Sync,
    ) -> Result<u32, BodyError> {
        pick(alpha, build, "build-land-select").await?;
        let _hit = alpha
            .world()
            .ground(&site.region, point.0, point.1)
            .timeout(WAIT)
            .click()
            .await?;
        wait_for_area(build, what, wanted).await
    }

    /// Select the rectangle from the site's south-west corner, `wide` metres
    /// east and [`SIDE`] north, with a drag on the ground, and wait until
    /// the grid has answered for it.
    async fn select_rectangle(
        alpha: &Viewer,
        build: &UiLocator,
        site: &Site,
        wide: f32,
    ) -> Result<(), BodyError> {
        pick(alpha, build, "build-land-select").await?;
        // Within half a step of the corners, which the drag snaps out to.
        let (west, south) = (site.west + 2.5, site.south + 2.5);
        let (east, north) = (site.west + wide - 2.5, site.south + SIDE - 2.5);
        let _landed = alpha
            .world()
            .ground(&site.region, west, south)
            .timeout(WAIT)
            .drag_to(east, north)
            .await?;
        let area = wide * SIDE;
        let _area = wait_for_area(build, "the dragged rectangle", |shown| {
            (f64::from(shown) - f64::from(area)).abs() < 0.5
        })
        .await?;
        Ok(())
    }

    /// The height the viewer has for the ground at the site's centre.
    async fn height(alpha: &Viewer, site: &Site) -> Result<f32, BodyError> {
        let (east, north) = site.centre();
        let [_east, _north, height] = alpha
            .world()
            .ground(&site.region, east, north)
            .timeout(PROBE_WAIT)
            .hover()
            .await?;
        Ok(height)
    }

    /// Wait until the ground at the site's centre stands at a height `wanted`
    /// accepts; that height.
    async fn wait_for_height(
        alpha: &Viewer,
        site: &Site,
        what: &str,
        wanted: impl Fn(f32) -> bool + Send + Sync,
    ) -> Result<f32, BodyError> {
        let mut last = None;
        let found = tokio::time::timeout(WAIT, async {
            loop {
                let now = height(alpha, site).await?;
                if wanted(now) {
                    return Ok::<f32, BodyError>(now);
                }
                last = Some(now);
                tokio::time::sleep(POLL).await;
            }
        })
        .await;
        match found {
            Ok(result) => result,
            Err(_elapsed) => {
                Err(format!("{what}: the ground at the centre of {site:?} is at {last:?} m").into())
            }
        }
    }

    /// Press the Land panel's Apply.
    async fn apply(alpha: &Viewer, build: &UiLocator) -> Result<(), BodyError> {
        let button = build.test_id("build-land-button:build-land-apply");
        let _live = alpha.expect(&button).timeout(WAIT).to_be_enabled().await?;
        let _pressed = button.click().await?;
        Ok(())
    }

    /// Press one of the Land panel's parcel buttons (`build-land-subdivide`,
    /// `build-land-join`) and say OK to the warning `template` it raises.
    async fn parcel_action(
        alpha: &Viewer,
        build: &UiLocator,
        key: &str,
        template: &str,
    ) -> Result<(), BodyError> {
        let button = build.test_id(&format!("build-land-button:{key}"));
        let _live = alpha.expect(&button).timeout(WAIT).to_be_enabled().await?;
        let _pressed = button.click().await?;
        acknowledge(alpha, template).await
    }

    /// Wait for the modal notice `template`, then answer it with its OK.
    async fn acknowledge(alpha: &Viewer, template: &str) -> Result<(), BodyError> {
        let _notice = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show(template)
            .await?;
        let ok = alpha.ui().test_id("toast-button:OK");
        let _ok = ok.click().await?;
        let _gone = alpha.expect(&ok).to_be_detached().await?;
        Ok(())
    }

    /// Open the Region / Estate window on the site's region, on its Terrain
    /// tab.
    async fn terrain_tab(alpha: &Viewer, site: &Site) -> Result<UiLocator, BodyError> {
        let _opened = alpha.menu_path(&REGION_ESTATE).await?;
        let window = alpha
            .ui()
            .window(&format!("about-region#{}", site.region_id));
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-terrain"))
            .click()
            .await?;
        Ok(window)
    }

    /// One of the Terrain tab's owner-only buttons, enabled.
    async fn terrain_button(
        alpha: &Viewer,
        window: &UiLocator,
        key: &str,
    ) -> Result<UiLocator, BodyError> {
        let button = window.test_id(&format!("about-region-button:about-region-terrain-{key}"));
        let _open = alpha.expect(&button).timeout(WAIT).to_be_enabled().await?;
        Ok(button)
    }

    /// Close `window` with its ✕.
    async fn close_window(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
        let _closed = window.test_id("floater-button:close").click().await?;
        let _gone = alpha.expect(window).to_be_hidden().await?;
        Ok(())
    }

    /// Download the region's RAW heightmap to `saved`, then bake the ground,
    /// from About Region's Terrain tab.
    async fn download_and_bake(alpha: &Viewer, site: &Site, saved: &Path) -> Result<(), BodyError> {
        let window = terrain_tab(alpha, site).await?;
        let download = terrain_button(alpha, &window, "download-raw").await?;
        let _asked = download.click().await?;
        let _dialog = alpha.answer_file_dialog(Some(saved)).await?;
        acknowledge(alpha, "FinishedRawDownload").await?;
        let raw = fs_err::read(saved)?;
        if raw.len() != 256 * 256 * 13 {
            return Err(format!(
                "a region's RAW heightmap is 256 × 256 samples of 13 bytes; this one is {} bytes",
                raw.len()
            )
            .into());
        }
        let _asked = terrain_button(alpha, &window, "bake")
            .await?
            .click()
            .await?;
        acknowledge(alpha, "ConfirmBakeTerrain").await?;
        close_window(alpha, &window).await
    }

    /// Upload `file` as the region's RAW heightmap from About Region's
    /// Terrain tab.
    async fn upload(alpha: &Viewer, site: &Site, file: &Path) -> Result<(), BodyError> {
        let window = terrain_tab(alpha, site).await?;
        let _asked = terrain_button(alpha, &window, "upload-raw")
            .await?
            .click()
            .await?;
        let _dialog = alpha.answer_file_dialog(Some(file)).await?;
        acknowledge(alpha, "RawUploadStarted").await?;
        close_window(alpha, &window).await
    }

    /// **The ground**: the RAW downloaded and the ground baked; Raise applied
    /// to a dragged rectangle lifts the ground there; Revert puts it back at
    /// the baked height; raised again, the RAW uploaded back puts it back too.
    async fn the_owner_raises_reverts_and_restores_the_ground(
        stage: &Stage,
    ) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let site = site(alpha).await?;
        let saved = stage.artifacts("Alpha")?.join("region-terrain.raw");
        let found = height(alpha, &site).await?;
        download_and_bake(alpha, &site, &saved).await?;

        let build = land_tool(alpha).await?;
        select_rectangle(alpha, &build, &site, SIDE).await?;
        pick(alpha, &build, "build-land-raise").await?;
        for _press in 0..RAISES {
            apply(alpha, &build).await?;
        }
        let _raised = wait_for_height(alpha, &site, "after Raise", |now| {
            now >= found + LIFT - HEIGHT_SLOP
        })
        .await?;

        pick(alpha, &build, "build-land-revert").await?;
        apply(alpha, &build).await?;
        let _reverted = wait_for_height(alpha, &site, "after Revert", |now| {
            (now - found).abs() <= HEIGHT_SLOP
        })
        .await?;

        pick(alpha, &build, "build-land-raise").await?;
        for _press in 0..RAISES {
            apply(alpha, &build).await?;
        }
        let _raised = wait_for_height(alpha, &site, "after Raise again", |now| {
            now >= found + LIFT - HEIGHT_SLOP
        })
        .await?;
        close_window(alpha, &build).await?;
        upload(alpha, &site, &saved).await?;
        let _restored = wait_for_height(alpha, &site, "after the RAW upload", |now| {
            (now - found).abs() <= HEIGHT_SLOP
        })
        .await?;
        Ok(())
    }

    /// **The parcels**: a rectangle dragged out and subdivided is a parcel of
    /// its own, of the rectangle's area; a rectangle over it and its
    /// neighbour, joined, makes it part of a parcel as large as the one it was
    /// cut from.
    async fn the_owner_subdivides_and_joins_a_parcel(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let site = site(alpha).await?;
        let build = land_tool(alpha).await?;
        let side = SIDE * SIDE;
        let whole = select_parcel_at(alpha, &build, &site, site.inside(), "before", |area| {
            f64::from(area) > f64::from(side)
        })
        .await?;

        select_rectangle(alpha, &build, &site, SIDE).await?;
        parcel_action(alpha, &build, "build-land-subdivide", "LandDivideWarning").await?;
        // The land beside it first: the parcel it was cut from, the square
        // smaller — a read-out the drag's own could not be mistaken for.
        let _rest = select_parcel_at(
            alpha,
            &build,
            &site,
            site.beside(),
            "beside the square, after Subdivide",
            |area| area.checked_add(64) == Some(whole),
        )
        .await?;
        let _cut = select_parcel_at(
            alpha,
            &build,
            &site,
            site.inside(),
            "after Subdivide",
            |area| (f64::from(area) - f64::from(side)).abs() < 0.5,
        )
        .await?;

        // A step wider: the new parcel and a strip of the one it came from.
        select_rectangle(alpha, &build, &site, SIDE + STEP).await?;
        parcel_action(alpha, &build, "build-land-join", "JoinLandWarning").await?;
        let _joined = select_parcel_at(alpha, &build, &site, site.inside(), "after Join", |area| {
            area == whole
        })
        .await?;
        close_window(alpha, &build).await?;
        Ok(())
    }

    /// The fake-grid stage: Alpha is the grid's estate owner.
    fn fake(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            // The first estate manager is the grid's estate owner.
            .estate_manager("Alpha")
    }

    /// The live stage: the local OpenSim, where the `estate-owner` avatar
    /// nextest's `live-opensim` profile claims owns the land.
    fn live(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .needs(Need::LiveGrid("land the avatar owns"))
            .needs(Need::OpenSim("the estate owner's login"))
    }

    /// **The ground, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_raises_reverts_and_restores_the_ground() -> Result<(), TestError> {
        fake("land_owner_ground").run(the_owner_raises_reverts_and_restores_the_ground)?;
        Ok(())
    }

    /// **The ground, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_raises_reverts_and_restores_the_ground() -> Result<(), TestError> {
        live("land_owner_ground_live").run(the_owner_raises_reverts_and_restores_the_ground)?;
        Ok(())
    }

    /// **The parcels, on the fake grid.**
    #[sl_e2e::stage_test]
    fn the_estate_owner_subdivides_and_joins_a_parcel() -> Result<(), TestError> {
        fake("land_owner_parcels").run(the_owner_subdivides_and_joins_a_parcel)?;
        Ok(())
    }

    /// **The parcels, on the local OpenSim.**
    #[sl_e2e::stage_test]
    fn a_live_estate_owner_subdivides_and_joins_a_parcel() -> Result<(), TestError> {
        live("land_owner_parcels_live").run(the_owner_subdivides_and_joins_a_parcel)?;
        Ok(())
    }

    /// The read-out's area is read through its grouping and with or without
    /// a parcel named.
    #[test]
    fn a_readout_states_its_area() {
        assert_eq!(read_area("Area: 64 m²"), Some((64, false)));
        assert_eq!(
            read_area("Area: 4,096 m² — Your Parcel"),
            Some((4_096, true))
        );
        assert_eq!(read_area("No land selected"), None);
    }
}
