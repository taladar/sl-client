//! End-to-end test for the **ambient wind noise** (`viewer-ambient-wind-sound`)
//! on the fake grid, through the automation's `wind` probe: the grid's stock
//! region sends a uniform east wind in its two wind patches, and the viewer
//! has to hear it only while its avatar flies, fading it in and out over the
//! reference's two seconds, and make it of the region's wind less the
//! avatar's own motion.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{Probe, WindReadout};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_viewer_driver::Viewer;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long the viewer may take to learn where its avatar is, and the
    /// region's wind.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a fade (two seconds of frames, however slowly a loaded
    /// machine draws them) is given.
    const FADE: Duration = Duration::from_secs(30);

    /// The stock region's east wind in metres per second, as the viewer reads
    /// the fixture's `1.0` back (the reference's `WIND_SCALE_HACK` doubles
    /// what the patches carry).
    const EAST_WIND: f32 = 2.0;

    /// How far a decoded wind may stray from the fixture's: the patch codec
    /// quantises.
    const WIND_TOLERANCE: f32 = 0.1;

    /// Read the wind once it has refreshed after the fade settled: the
    /// targets follow the fade every tenth of a second, so a read straight
    /// after the fade reached its end can still carry the step before.
    async fn settled_wind(alpha: &Viewer) -> Result<WindReadout, BodyError> {
        tokio::time::sleep(Duration::from_millis(500)).await;
        Ok(alpha.wind().await?)
    }

    /// **The wind is heard while flying and not on the ground**: standing,
    /// the wind is silent and faded out though the region's wind is known;
    /// flying, it fades in to full and the noise has a gain, made of the
    /// region's east wind; landing again, it fades back out to silence.
    #[sl_e2e::stage_test]
    fn the_wind_is_heard_while_flying_and_fades_out_on_landing() -> Result<(), TestError> {
        StageBuilder::new("ambient_wind")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            // A live grid's wind changes, and may be still.
            .needs(Need::Content("the stock region's steady east wind"))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _placed = alpha
                    .expect_state(Probe::Agent)
                    .at("/position")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let _blowing = alpha
                    .expect_state(Probe::Wind)
                    .at("/region_wind")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;

                // Standing: the region's wind is known, and not heard.
                let standing = settled_wind(alpha).await?;
                assert!(!standing.heard, "the wind is heard standing: {standing:?}");
                assert!(standing.fade <= 0.0, "faded in standing: {standing:?}");
                assert!(
                    standing.gain <= 0.0,
                    "the wind sounds standing: {standing:?}"
                );
                let [east, north] = standing.region_wind.ok_or("the region's wind went away")?;
                assert!(
                    (east - EAST_WIND).abs() < WIND_TOLERANCE && north.abs() < WIND_TOLERANCE,
                    "the region's wind is not the fixture's east wind: {standing:?}"
                );

                // Flying: it fades in to full, with a gain.
                alpha.press("f").await?;
                let _heard = alpha
                    .expect_state(Probe::Wind)
                    .at("/heard")
                    .timeout(WAIT)
                    .to_equal(json!(true))
                    .await?;
                let _full = alpha
                    .expect_state(Probe::Wind)
                    .at("/fade")
                    .timeout(FADE)
                    .to_equal(json!(1.0))
                    .await?;
                let flying = settled_wind(alpha).await?;
                assert!(flying.gain > 0.0, "the full wind is silent: {flying:?}");
                assert!(
                    (0.0..=1.0).contains(&flying.pan_right),
                    "the pan is out of range: {flying:?}"
                );
                let [forward, left, up] = flying.apparent;
                assert!(
                    forward.hypot(left).hypot(up) > 0.0,
                    "no apparent wind while flying in an east wind: {flying:?}"
                );

                // Landed: it fades back out to silence.
                alpha.press("f").await?;
                let _landed = alpha
                    .expect_state(Probe::Wind)
                    .at("/heard")
                    .timeout(WAIT)
                    .to_equal(json!(false))
                    .await?;
                let _faded = alpha
                    .expect_state(Probe::Wind)
                    .at("/fade")
                    .timeout(FADE)
                    .to_equal(json!(0.0))
                    .await?;
                let landed = settled_wind(alpha).await?;
                assert!(
                    landed.gain <= 0.0,
                    "the wind still sounds landed: {landed:?}"
                );
                Ok(())
            })?;
        Ok(())
    }
}
