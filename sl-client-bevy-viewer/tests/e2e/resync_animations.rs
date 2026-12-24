//! End-to-end test of World ▸ Resync Animations
//! ([[viewer-resync-animations]]): an animation the own avatar has been
//! playing for a while starts again from the top, through the automation's
//! `animations` probe.
//!
//! The fake grid's `scripts` scene has the pose ball: sat on, it starts its
//! `Pose` on the sitter, which plays until the avatar stands. The stage waits
//! until the pose has played for a few seconds, resyncs, and then has to see
//! it played for less than that, under the same sequence number: restarted
//! by the viewer, not by the grid.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::PlayingAnimationReadout;
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_fake_grid::fixtures::scenarios;
    use sl_fake_grid::fixtures::scripts_scene::{POSE_ANIMATION, POSE_BALL};
    use sl_viewer_driver::Viewer;
    use tokio::time::Instant;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer is given to show what the grid sent, and to show
    /// what the resync did.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long the pose plays before the resync, on the viewer's clock. A
    /// restart reads less than this unless the viewer's clock ran this long
    /// between the restart and the first read after it, which no frame does.
    const PLAYED: f32 = 3.0;

    /// How often the pose is read while waiting.
    const POLL: Duration = Duration::from_millis(250);

    /// World ▸ Resync Animations.
    const RESYNC: [&str; 2] = ["menu-bar-world", "menu-bar-resync-animations"];

    /// The pose as the own avatar plays it, once it does.
    async fn own_pose(alpha: &Viewer) -> Result<Option<PlayingAnimationReadout>, BodyError> {
        let me = alpha.agent().await?.agent_id;
        let animations = alpha.animations().await?;
        Ok(animations
            .avatars
            .into_iter()
            .filter(|avatar| Some(avatar.id) == me)
            .flat_map(|avatar| avatar.animations)
            .find(|animation| animation.id == POSE_ANIMATION))
    }

    /// Read the pose until `done` accepts it, or fail with `what` after
    /// [`WAIT`].
    async fn wait_for_pose(
        alpha: &Viewer,
        what: &str,
        done: impl Fn(&PlayingAnimationReadout) -> bool,
    ) -> Result<PlayingAnimationReadout, BodyError> {
        let deadline = Instant::now()
            .checked_add(WAIT)
            .ok_or("the wait's deadline is out of range")?;
        let mut last = None;
        while Instant::now() < deadline {
            if let Some(pose) = own_pose(alpha).await? {
                if done(&pose) {
                    return Ok(pose);
                }
                last = Some(pose);
            }
            tokio::time::sleep(POLL).await;
        }
        Err(format!("{what}; the pose last read {last:?}").into())
    }

    /// **The pose starts again from the top**: played for a few seconds, it
    /// is back near its start after the resync, still under the sequence
    /// number the grid gave it and still playing.
    #[sl_e2e::stage_test]
    fn a_resync_restarts_the_animation_the_avatar_plays() -> Result<(), TestError> {
        let scene = scenarios::scenario("scripts").ok_or("no scripts scene")?;
        StageBuilder::new("resync_animations")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(scene.dress(RegionConfig::default()))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _clicked = alpha
                    .world()
                    .object_named(POSE_BALL)
                    .timeout(WAIT)
                    .touch()
                    .await?;

                let before = wait_for_pose(alpha, "the pose never played long enough", |pose| {
                    !pose.stopping && pose.time >= PLAYED
                })
                .await?;
                let _picked = alpha.menu_path(&RESYNC).await?;
                // Without a restart the pose's time only grows, so it never
                // reads less than before.
                let after = wait_for_pose(alpha, "the pose did not start again", |pose| {
                    pose.time < before.time
                })
                .await?;
                assert_eq!(
                    after.sequence, before.sequence,
                    "the viewer restarted it, not the grid: before {before:?}, after {after:?}"
                );
                assert!(
                    !after.stopping,
                    "the restarted pose is easing out: {after:?}"
                );
                Ok(())
            })?;
        Ok(())
    }
}
