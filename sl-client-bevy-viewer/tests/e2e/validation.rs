//! The end-to-end test that shows the viewer's shaders and pipelines to the
//! Khronos Vulkan validation layer, on the fake grid, process backend only.
//!
//! Every other test runs with the layer off (`.cargo/config.toml` sets
//! `WGPU_VALIDATION=0`): under it each frame took six times as long, and the
//! e2e tier waits out frames. wgpu's own validation, which panics on a misuse
//! of its API, is on in every test regardless; the layer adds the checks of
//! the Vulkan specification below it. Bevy specialises a pipeline only for
//! what a camera sees, so the avatar turns a full circle in the catalogue
//! scene — one prim per rendering feature, and an NPC — with the build
//! window open, and the stage fails the run on any report of the layer
//! (`StageBuilder::vulkan_validation`).

#[cfg(test)]
mod test {
    use core::time::Duration;

    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_fake_grid::fixtures::scenarios;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the scene may take to go quiet after a turn: new pipelines
    /// compile under the layer.
    const SETTLE: Duration = Duration::from_secs(120);

    /// The turns the avatar makes, each held for [`TURN_FRAMES`]: a full
    /// circle and more at the avatar's turn rate.
    const TURNS: usize = 8;

    /// How many frames each turn holds the key.
    const TURN_FRAMES: u32 = 30;

    /// **The viewer's pipelines pass the Vulkan validation layer.** The
    /// catalogue scene, seen all round with the build window open, and not
    /// one report of the layer in the viewer's log.
    #[test]
    fn the_catalogue_scene_passes_the_vulkan_validation_layer() -> Result<(), TestError> {
        let scenario =
            scenarios::scenario("catalogue").ok_or("the catalogue scenario is not registered")?;
        StageBuilder::new("vulkan_validation")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(scenario.dress(RegionConfig::default()))
            .needs(Need::Content(
                "the catalogue scene, one prim per rendering feature",
            ))
            .vulkan_validation()
            .run(async |stage: &Stage| -> Result<(), BodyError> {
                let alpha = &stage.viewer("Alpha")?;
                for _turn in 0..TURNS {
                    alpha.hold("ArrowLeft", TURN_FRAMES).await?;
                    alpha.wait_until_quiet(SETTLE).await?;
                }
                let _build = alpha.open_floater("build-tools").await?;
                alpha.wait_until_quiet(SETTLE).await?;
                Ok(())
            })?;
        Ok(())
    }
}
