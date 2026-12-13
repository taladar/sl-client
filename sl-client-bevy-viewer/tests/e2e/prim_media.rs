//! End-to-end tests for **media on a prim** kept by the region
//! (`server-fake-grid-object-media-region`): a face's media is the region's,
//! and when another avatar's session changes it, every viewer in the region
//! is sent the prim again with a new media version and has to fetch the
//! media anew.
//!
//! The viewers run without the web engine, so no page loads: the Nearby
//! Media window names a face it holds no surface for by the address its
//! media shows, which is the record the viewer last fetched.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::world::{box_prim, region_wide_parcel};
    use sl_fake_grid::{ImitatedGrid, RegionConfig, RegionFixture};
    use sl_proto::{
        AgentKey, Llsd, MediaEntry, ObjectKey, ObjectMediaAnswer, ObjectMediaCall,
        ObjectMediaNavigateRequest, OwnerKey, ParcelKey, RegionLocalObjectId, RegionLocalParcelId,
        Uuid, Vector,
    };
    use sl_viewer_driver::Viewer;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the viewer has to take in may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// The address the screen's media starts at.
    const FIRST: &str = "https://first.example/";

    /// The address the other avatar navigates it to.
    const SECOND: &str = "https://second.example/page";

    /// The screen's region-local id.
    const SCREEN: RegionLocalObjectId = RegionLocalObjectId(0x3ED);

    /// The screen's key.
    fn screen_key() -> ObjectKey {
        ObjectKey::from(Uuid::from_u128(0x3ED5))
    }

    /// A region of one public parcel and a screen beside the arrival point,
    /// owned by neither viewer's avatar, its face 0 showing [`FIRST`] to
    /// anybody who may navigate it.
    fn region() -> Result<RegionConfig, TestError> {
        let owner = AgentKey::from(Uuid::from_u128(0x3ED0));
        let mut fixture = RegionFixture::new();
        fixture.world.add_parcel(
            region_wide_parcel(RegionLocalParcelId(1), OwnerKey::Agent(owner), "Screens"),
            ParcelKey::from(Uuid::from_u128(0x3EDA)),
            0.0,
        );
        fixture.world.objects.push(box_prim(
            SCREEN,
            screen_key(),
            owner,
            Vector {
                x: 130.0,
                y: 128.0,
                z: 25.5,
            },
            Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        ));
        let first = FIRST.parse::<url::Url>()?;
        let mut faces = vec![None; 6];
        if let Some(face) = faces.first_mut() {
            *face = Some(MediaEntry {
                home_url: Some(first.clone()),
                current_url: Some(first),
                ..MediaEntry::default()
            });
        }
        fixture.media = vec![(screen_key(), faces)];
        Ok(fixture.into_region(RegionConfig::default()))
    }

    /// Wait until viewer `viewer`'s Nearby Media window lists the screen's
    /// face under `address`.
    async fn listed(viewer: &Viewer, address: &str) -> Result<(), BodyError> {
        let window = viewer.ui().window("nearby-media");
        let _row = viewer
            .expect(&window.get(Locator::role(Role::Text).named(address)))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// **A viewer fetches a prim's media again when another avatar navigates
    /// it**: both viewers list the screen's face at its first address; Beta's
    /// session navigates it, which the grid takes; Alpha's viewer, sent the
    /// prim with a new media version, fetches the media and lists the face at
    /// the new address — as does Beta's own.
    async fn another_avatars_navigation_is_fetched(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let beta = &stage.viewer("Beta")?;
        for viewer in [alpha, beta] {
            let _opened = viewer.ui().button("Nearby media").click().await?;
            listed(viewer, FIRST).await?;
        }

        let answer = stage
            .agent("Beta")
            .await?
            .object_media(&ObjectMediaCall::Navigate(Ok(ObjectMediaNavigateRequest {
                object_id: screen_key(),
                face: 0,
                url: SECOND.to_owned(),
            })))
            .await;
        assert!(
            matches!(
                answer,
                ObjectMediaAnswer::Body(Llsd::Undef) | ObjectMediaAnswer::NoBody
            ),
            "the grid refused the navigation: {answer:?}"
        );

        listed(alpha, SECOND).await?;
        listed(beta, SECOND).await?;
        let stale = alpha
            .ui()
            .window("nearby-media")
            .get(Locator::role(Role::Text).named(FIRST))
            .count()
            .await?;
        assert_eq!(stale, 0, "Alpha still lists the face at its old address");
        Ok(())
    }

    /// A two-viewer stage on the region of [`region`], run as `flavour`.
    fn stage(name: &str, flavour: ImitatedGrid) -> Result<StageBuilder, TestError> {
        Ok(StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .viewer("Beta")
            .region(region()?)
            .configure_grid(move |grid| grid.imitates(flavour)))
    }

    /// [`another_avatars_navigation_is_fetched`] on the Second Life flavour.
    #[sl_e2e::stage_test]
    fn another_avatars_navigation_is_fetched_on_second_life() -> Result<(), TestError> {
        stage("prim_media_navigate_second_life", ImitatedGrid::SecondLife)?
            .run(another_avatars_navigation_is_fetched)?;
        Ok(())
    }

    /// [`another_avatars_navigation_is_fetched`] on the OpenSim flavour.
    #[sl_e2e::stage_test]
    fn another_avatars_navigation_is_fetched_on_opensim() -> Result<(), TestError> {
        stage("prim_media_navigate_opensim", ImitatedGrid::OpenSim)?
            .run(another_avatars_navigation_is_fetched)?;
        Ok(())
    }
}
