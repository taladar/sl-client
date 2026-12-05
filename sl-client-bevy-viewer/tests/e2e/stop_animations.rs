//! End-to-end test for Avatar ▸ Avatar Health's two stops
//! ([[viewer-stop-animating-me]]): what each makes the grid hear, against
//! both flavours of the fake grid.
//!
//! The reference's `LLAgent::stopCurrentAnimations` sends, in order: one
//! `AgentAnimation` stopping the own avatar's signalled set (here the `stand`
//! every arriving avatar is put in), the reset (a stop of the nil id), for the
//! revoking entry a `RevokePermissions` naming the region's id with the two
//! animation permissions, and a start of `stand`. What the grids then do with
//! it was measured by the `animations` conformance case and is the fake
//! grid's business; this test holds the viewer to what it says.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use pretty_assertions::assert_eq;
    use sl_e2e::{BodyError, Stage, StageBuilder};
    use sl_fake_grid::ImitatedGrid;
    use sl_fake_grid::animations::STAND;
    use sl_proto::{ServerEvent, Uuid};
    use tokio::sync::broadcast;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the grid is given to hear a stop out.
    const WAIT: Duration = Duration::from_secs(60);

    /// The Avatar ▸ Avatar Health ▸ revoking stop.
    const STOP_AND_REVOKE: [&str; 3] = [
        "menu-bar-avatar",
        "menu-bar-avatar-health",
        "menu-bar-stop-animations-revoke",
    ];

    /// `TRIGGER_ANIMATION | OVERRIDE_ANIMATIONS`.
    const ANIMATION_PERMISSIONS: i32 = 0x10 | 0x8000;

    /// What the grid heard of a stop, in order.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Heard {
        /// An `AgentAnimation`, as `(animation, start)` pairs.
        Animations(Vec<(Uuid, bool)>),
        /// A `RevokePermissions`, target and bits.
        Revoke(Uuid, i32),
    }

    /// Listen until the grid hears the stop's last message, the start of
    /// `stand`, and return what it heard of it on the way.
    async fn hear_a_stop(
        heard: &mut broadcast::Receiver<ServerEvent>,
    ) -> Result<Vec<Heard>, BodyError> {
        let restarted = vec![(STAND, true)];
        let listened = tokio::time::timeout(WAIT, async {
            let mut seen = Vec::new();
            loop {
                match heard.recv().await {
                    Ok(ServerEvent::AgentAnimation { animations, .. }) => {
                        let pairs: Vec<(Uuid, bool)> = animations
                            .into_iter()
                            .map(|(animation, start)| (animation.uuid(), start))
                            .collect();
                        let last = pairs == restarted;
                        seen.push(Heard::Animations(pairs));
                        if last {
                            return Ok(seen);
                        }
                    }
                    Ok(ServerEvent::RevokeScriptPermissions {
                        object_id,
                        permissions,
                    }) => seen.push(Heard::Revoke(object_id.uuid(), permissions.0)),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match listened {
            Ok(Ok(seen)) => Ok(seen),
            Ok(Err(error)) => Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => Err("the grid never heard the stop end with a start of stand".into()),
        }
    }

    /// **Both stops, on each flavour**: the revoking entry stops the set,
    /// resets the overrides, revokes the animation permissions from every
    /// script in the region and starts `stand` again; the plain stop, on its
    /// `Alt+Shift+A`, does the same without the revoke.
    #[test]
    fn both_stops_reach_the_grid_as_the_reference_sends_them() -> Result<(), TestError> {
        for (flavour, name) in [
            (ImitatedGrid::SecondLife, "stop_animations_second_life"),
            (ImitatedGrid::OpenSim, "stop_animations_open_sim"),
        ] {
            StageBuilder::new(name)
                .viewer_binary(VIEWER)
                .viewer("Alpha")
                .configure_grid(move |grid| grid.imitates(flavour))
                .run(async |stage: &Stage| {
                    let alpha = &stage.viewer("Alpha")?;
                    let agent = stage.agent("Alpha").await?;
                    let region = agent.with_sim(|sim| sim.region_id()).await;
                    let mut heard = agent.events();

                    let _picked = alpha.menu_path(&STOP_AND_REVOKE).await?;
                    assert_eq!(
                        hear_a_stop(&mut heard).await?,
                        vec![
                            Heard::Animations(vec![(STAND, false)]),
                            Heard::Animations(vec![(Uuid::nil(), false)]),
                            Heard::Revoke(region, ANIMATION_PERMISSIONS),
                            Heard::Animations(vec![(STAND, true)]),
                        ],
                        "{flavour:?}: the revoking stop"
                    );

                    alpha.press("Alt+Shift+A").await?;
                    assert_eq!(
                        hear_a_stop(&mut heard).await?,
                        vec![
                            Heard::Animations(vec![(STAND, false)]),
                            Heard::Animations(vec![(Uuid::nil(), false)]),
                            Heard::Animations(vec![(STAND, true)]),
                        ],
                        "{flavour:?}: the plain stop"
                    );
                    Ok(())
                })?;
        }
        Ok(())
    }
}
