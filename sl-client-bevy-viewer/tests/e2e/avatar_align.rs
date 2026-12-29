//! End-to-end test of the Compass ([[viewer-avatar-alignment-tools]]): opened
//! from Avatar ▸ Movement, a click on the middle of its rose turns the avatar
//! to face the resident beside it, its buttons snap and step the heading, each
//! turn reaches the grid, and the small form takes over and closes again.

#[cfg(test)]
mod test {
    use core::time::Duration;
    use std::time::Instant;

    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_fake_grid::fixtures::catalogue::{NPC_X, ROW_Y};
    use sl_fake_grid::fixtures::scenarios;
    use sl_proto::{RegionCoordinates, Rotation, ServerEvent};
    use sl_viewer_driver::Viewer;

    use crate::two_avatars::test::grid_hears;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer is given to show something.
    const WAIT: Duration = Duration::from_secs(60);

    /// Avatar ▸ Movement ▸ Avatar alignment.
    const COMPASS: [&str; 3] = [
        "menu-bar-avatar",
        "menu-bar-movement",
        "menu-bar-avatar-alignment",
    ];

    /// How far a heading may be off, in degrees.
    const TOLERANCE: f32 = 0.2;

    /// The angle between two bearings, in degrees.
    fn apart(left: f32, right: f32) -> f32 {
        let turn = (left - right).rem_euclid(360.0);
        turn.min(360.0 - turn)
    }

    /// The compass bearing of a heading in radians from east.
    fn bearing(heading: f32) -> f32 {
        (90.0 - heading.to_degrees()).rem_euclid(360.0)
    }

    /// Wait until the viewer's avatar faces `wanted`, a compass bearing.
    async fn faces(alpha: &Viewer, wanted: f32) -> Result<(), BodyError> {
        let started = Instant::now();
        loop {
            let held = alpha.agent().await?.heading.map(bearing);
            if held.is_some_and(|held| apart(held, wanted) <= TOLERANCE) {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the avatar faces {held:?}, not {wanted}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The bearing a body rotation about the up axis faces.
    fn body_bearing(rotation: &Rotation) -> f32 {
        bearing(2.0 * rotation.z.atan2(rotation.s))
    }

    /// **The compass turns the avatar**: towards the resident beside it, to the
    /// nearest compass point and by a step, on the grid as in the viewer.
    #[sl_e2e::stage_test]
    fn the_compass_turns_the_avatar() -> Result<(), TestError> {
        let scene = scenarios::scenario("catalogue").ok_or("no catalogue scene")?;
        StageBuilder::new("avatar_align")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(scene.dress(RegionConfig::default()))
            // The standing resident is north-west of here, off every compass
            // point, and nearer than the seated one further west.
            .start_position(RegionCoordinates::new(NPC_X + 3.0, ROW_Y - 4.0, 26.0))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let _drawn = alpha
                    .world()
                    .avatar("Catalogue")
                    .timeout(WAIT)
                    .node()
                    .await?;
                let [east, north, _up] = alpha
                    .agent()
                    .await?
                    .position
                    .ok_or("the viewer reports no position")?;
                let towards = (NPC_X - east).atan2(ROW_Y - north).to_degrees();

                let _picked = alpha.menu_path(&COMPASS).await?;
                let window = alpha.ui().window("avatar-align");
                let rose = window.get(Locator::role(Role::Group).name_key("avatar-align-rose"));
                let _shown = alpha.expect(&rose).timeout(WAIT).to_be_visible().await?;
                let button = |name: &str| window.get(Locator::role(Role::Button).name_key(name));

                let artifacts = stage.artifacts("Alpha")?.to_path_buf();
                let _faced = rose.click().await?;
                let _shot = alpha
                    .screenshot(&artifacts.join("compass-faced.png"), None)
                    .await?;
                faces(alpha, towards).await?;
                let _snapped = button("avatar-align-nearest-cardinal").click().await?;
                faces(alpha, 315.0).await?;
                let _right = button("avatar-align-right-10-name").click().await?;
                faces(alpha, 325.0).await?;
                let mut heard = agent.events();
                let _left = button("avatar-align-left-90-name").click().await?;
                faces(alpha, 235.0).await?;
                let _heard = grid_hears(&mut heard, "the turn", |event| {
                    matches!(event, ServerEvent::AgentUpdate(update)
                        if apart(body_bearing(&update.body_rotation), 235.0) <= TOLERANCE)
                })
                .await?;

                let _shot = alpha
                    .screenshot(&artifacts.join("compass.png"), None)
                    .await?;

                let _mini = button("avatar-align-mini-name").click().await?;
                let small = alpha.ui().window("avatar-align-mini");
                let step =
                    small.get(Locator::role(Role::Button).name_key("avatar-align-right-1-name"));
                let _shown = alpha.expect(&step).timeout(WAIT).to_be_visible().await?;
                let _hidden = alpha.expect(&rose).timeout(WAIT).to_be_hidden().await?;
                let _right = step.click().await?;
                faces(alpha, 236.0).await?;
                let _shot = alpha
                    .screenshot(&artifacts.join("compass-mini.png"), None)
                    .await?;

                let _closed = alpha.menu_path(&COMPASS).await?;
                let _hidden = alpha.expect(&step).timeout(WAIT).to_be_hidden().await?;
                Ok(())
            })?;
        Ok(())
    }
}
