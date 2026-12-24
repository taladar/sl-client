//! End-to-end test of the Animation Explorer ([[viewer-animation-explorer]]):
//! an object's animation on the own avatar is listed under the object's name
//! while it plays, and its Stop and Revoke reaches the grid as the reference
//! sends it.
//!
//! The fake grid's `scripts` scene has the pose ball: sat on, it is granted
//! `PERMISSION_TRIGGER_ANIMATION` and starts its `Pose` on the sitter, which
//! the grid lists with the ball as the source. The window is opened only
//! after that, so the row is the one recorded while it was closed.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_automation_proto::{Locator, Role};
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_fake_grid::fixtures::scenarios;
    use sl_fake_grid::fixtures::scripts_scene::{POSE_ANIMATION, POSE_BALL, key};
    use sl_proto::{ServerEvent, Uuid};
    use tokio::sync::broadcast;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer is given to show what the grid sent, and the grid
    /// to hear what the viewer sends.
    const WAIT: Duration = Duration::from_secs(60);

    /// World ▸ Animation Explorer.
    const OPEN_EXPLORER: [&str; 2] = ["menu-bar-world", "menu-bar-animation-explorer"];

    /// What the grid heard of a Stop and Revoke, in order.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Heard {
        /// An `AgentAnimation`, as `(animation, start)` pairs.
        Animations(Vec<(Uuid, bool)>),
        /// A `RevokePermissions`, target and bits.
        Revoke(Uuid, i32),
    }

    /// Listen until the grid hears a `RevokePermissions`, and return what it
    /// heard of animations and revokes on the way.
    async fn hear_a_revoke(
        heard: &mut broadcast::Receiver<ServerEvent>,
    ) -> Result<Vec<Heard>, BodyError> {
        let listened = tokio::time::timeout(WAIT, async {
            let mut seen = Vec::new();
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::AgentAnimation { animations, .. }) => {
                        seen.push(Heard::Animations(
                            animations
                                .into_iter()
                                .map(|(animation, start)| (animation.uuid(), start))
                                .collect(),
                        ));
                    }
                    Ok(ServerEvent::RevokeScriptPermissions {
                        object_id,
                        permissions,
                    }) => {
                        seen.push(Heard::Revoke(object_id.uuid(), permissions.0));
                        return Ok(seen);
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match listened {
            Ok(Ok(seen)) => Ok(seen),
            Ok(Err(error)) => Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => Err("the grid never heard a revoke".into()),
        }
    }

    /// **The pose ball's animation in the explorer**: listed under the
    /// ball's name as still playing; Stop and Revoke stops it and revokes
    /// every permission of the ball, and the row then says how long ago it
    /// started.
    #[sl_e2e::stage_test]
    fn an_objects_animation_is_listed_and_stopped_and_revoked() -> Result<(), TestError> {
        let scene = scenarios::scenario("scripts").ok_or("no scripts scene")?;
        StageBuilder::new("animation_explorer")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .region(scene.dress(RegionConfig::default()))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let me = stage.account_name("Alpha")?.to_owned();
                let ball = key(POSE_BALL).ok_or("no pose ball")?;
                let agent = stage.agent("Alpha").await?;

                let _clicked = alpha
                    .world()
                    .object_named(POSE_BALL)
                    .timeout(WAIT)
                    .touch()
                    .await?;
                let _posing = alpha
                    .expect_chat()
                    .from(POSE_BALL)
                    .timeout(WAIT)
                    .to_contain(&format!("Posing {me}"))
                    .await?;

                let _picked = alpha.menu_path(&OPEN_EXPLORER).await?;
                let window = alpha.ui().window("animation-explorer");
                let row = window.get(Locator::role(Role::ListItem).name_containing(POSE_BALL));
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                // A row is called what its cells say, joined by spaces.
                let playing = window.get(
                    Locator::role(Role::ListItem)
                        .name_containing(format!("{POSE_BALL} Still playing")),
                );
                let _playing = alpha.expect(&playing).timeout(WAIT).to_be_visible().await?;

                let mut heard = agent.events();
                let _selected = row.click().await?;
                let _pressed = window
                    .get(
                        Locator::role(Role::Button)
                            .name_key("animation-explorer-action-stop-revoke"),
                    )
                    .click()
                    .await?;
                assert_eq!(
                    hear_a_revoke(&mut heard).await?,
                    vec![
                        Heard::Animations(vec![(POSE_ANIMATION, false)]),
                        Heard::Revoke(ball.uuid(), -1),
                    ],
                    "the stop, then the revoke of every bit"
                );

                // The count is a Fluent placeable, between isolation marks.
                let stopped =
                    window.get(Locator::role(Role::ListItem).name_containing(" seconds ago"));
                let _stopped = alpha.expect(&stopped).timeout(WAIT).to_be_visible().await?;
                Ok(())
            })?;
        Ok(())
    }
}
