//! End-to-end test of the Hover Height window ([[viewer-hover-height]]):
//! opened from the own avatar's pie, its slider and its buttons tell the grid,
//! its checkbox takes the camera along, and the height is there again after a
//! relog. That the avatar is drawn that much higher is the full-stack test's
//! `a_hover_height_lifts_a_standing_avatar_and_it_stays_up`.

#[cfg(test)]
mod test {
    use core::time::Duration;
    use std::time::Instant;

    use sl_automation_proto::{HeldModifiers, Locator, NodeValue, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_viewer_driver::{UiLocator, Viewer};

    use crate::objects::test::pie;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer is given to show something.
    const WAIT: Duration = Duration::from_secs(60);

    /// How far the camera may be off, in metres.
    const TOLERANCE: f32 = 0.1;

    /// Wait until the grid holds a hover height of `wanted` metres.
    async fn grid_holds(stage: &Stage, wanted: f32) -> Result<(), BodyError> {
        let started = Instant::now();
        loop {
            let held = stage
                .agent("Alpha")
                .await?
                .with_sim(|sim| sim.agent_preferences().hover_height)
                .await;
            if held.is_some_and(|held| (f64::from(wanted) - held).abs() < 1e-4) {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the grid holds {held:?}, not {wanted}").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// How high up the camera is, in metres.
    async fn eye_height(alpha: &Viewer) -> Result<f32, BodyError> {
        let [_east, _north, up] = alpha
            .agent()
            .await?
            .camera_eye
            .ok_or("the viewer reports no camera")?;
        Ok(up)
    }

    /// Wait until the camera has come to rest `wanted` metres up.
    async fn eye_at(alpha: &Viewer, wanted: f32) -> Result<(), BodyError> {
        let started = Instant::now();
        loop {
            let up = eye_height(alpha).await?;
            if (up - wanted).abs() <= TOLERANCE {
                return Ok(());
            }
            if started.elapsed() >= WAIT {
                return Err(format!("the camera is {up} m up, not {wanted} m").into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Open the window from the own avatar's pie; its frame and its slider.
    async fn open(alpha: &Viewer) -> Result<(UiLocator, UiLocator), BodyError> {
        pie(
            alpha,
            &alpha.world().me().timeout(WAIT),
            &["pie-avatar-appearance", "pie-avatar-hover-height"],
        )
        .await?;
        let window = alpha.ui().window("hover-height");
        let slider = window.get(Locator::role(Role::Slider));
        let _shown = alpha.expect(&slider).timeout(WAIT).to_be_visible().await?;
        Ok((window, slider))
    }

    /// **The Hover Height window sets the avatar's height**: by its slider and
    /// its buttons, on the grid as in the viewer, and again at the next login.
    #[sl_e2e::stage_test]
    fn the_hover_height_window_sets_the_height() -> Result<(), TestError> {
        StageBuilder::new("hover_height")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(RegionConfig::default())
            .run(async |stage: &Stage| {
                let alpha = stage.viewer("Alpha")?;
                // The height of the login, whatever it is, is sent.
                grid_holds(stage, 0.0).await?;

                let (window, slider) = open(&alpha).await?;
                let eye = eye_height(&alpha).await?;
                let button = |name: &str| window.get(Locator::role(Role::Button).name_key(name));

                let _raised = button("hover-height-raise-name").click().await?;
                grid_holds(stage, 0.01).await?;
                slider.press("End").await?;
                grid_holds(stage, 3.0).await?;
                let _shot = alpha
                    .screenshot(&stage.artifacts("Alpha")?.join("hover-height.png"), None)
                    .await?;
                eye_at(&alpha, eye).await?;
                window.get(Locator::role(Role::Checkbox)).check().await?;
                eye_at(&alpha, eye + 3.0).await?;

                let _reset = button("hover-height-reset-name").click().await?;
                grid_holds(stage, 0.0).await?;
                eye_at(&alpha, eye).await?;
                let _lowered = button("hover-height-lower-name").click().await?;
                grid_holds(stage, -0.01).await?;

                // Not far up: the pie is opened with a click at the avatar's
                // place on the grid, which a body far above it is not at.
                let _raised = button("hover-height-raise-name")
                    .click_holding(HeldModifiers::Shift)
                    .await?;
                grid_holds(stage, -0.009).await?;
                let alpha = stage.relog("Alpha").await?;
                grid_holds(stage, -0.009).await?;
                let (_window, slider) = open(&alpha).await?;
                let kept = slider.value().await?;
                assert!(
                    matches!(kept, Some(NodeValue::Number(height)) if (height + 0.009).abs() < 1e-4),
                    "the slider came back at {kept:?}"
                );
                Ok(())
            })?;
        Ok(())
    }
}
