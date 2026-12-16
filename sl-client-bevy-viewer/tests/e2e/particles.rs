//! End-to-end tests for particle emitters on a live grid
//! ([[test-e2e-live-particle-emitters]]): a rezzed prim's script starts a
//! steady particle stream and then changes its floating text twice a second,
//! so the grid sends the prim, particle system and all, again and again. The
//! viewer's particle probe must show one cloud for it the whole time, never
//! emptied and never restarted, however many updates repeat the system; a
//! touch stops the stream with `llParticleSystem([])` alone, and the cloud is
//! retired while the prim stays — which it was not, until the object refresh
//! compared the particle block among the blocks it watches.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{Locator, ParticleCloudReadout, Probe, Role, WorldLocator};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long a change may take to reach the viewer's state.
    const WAIT: Duration = Duration::from_secs(30);

    /// How long the emitter's script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// The name of the prim that emits (with the run's stamp).
    const EMITTER: &str = "Emits Particles";

    /// The emitter's script, one line, as the editor is typed into key by
    /// key. A burst of two small particles every tenth of a second, each
    /// living three seconds, is a stream that never runs dry; the timer then
    /// counts up in the prim's floating text every half second, and each new
    /// text is an object update that carries the particle system again. A
    /// touch stops the timer and the stream, and says [`STOPPED`] to the
    /// owner: so the update that stops the stream changes nothing else on
    /// the prim, which is what a viewer that refreshed the emitter only along
    /// with other blocks never heard of.
    const EMITTER_SCRIPT: &str = "integer n; default { state_entry() { llParticleSystem([\
        PSYS_SRC_PATTERN, PSYS_SRC_PATTERN_EXPLODE, PSYS_SRC_BURST_RATE, 0.1, \
        PSYS_SRC_BURST_PART_COUNT, 2, PSYS_PART_MAX_AGE, 3.0, PSYS_SRC_BURST_SPEED_MIN, 0.3, \
        PSYS_SRC_BURST_SPEED_MAX, 0.5, PSYS_PART_START_SCALE, <0.1, 0.1, 0.0>]); \
        llSetTimerEvent(0.5); } timer() { llSetText((string)(++n), <1.0, 1.0, 1.0>, 1.0); } \
        touch_start(integer touched) { llSetTimerEvent(0.0); llParticleSystem([]); \
        llOwnerSay(\"stopped\"); } }";

    /// What the emitter says to its owner once a touch stopped it.
    const STOPPED: &str = "stopped";

    /// How many new texts — object updates carrying the system — the stream
    /// is watched through.
    const UPDATES: u32 = 12;

    /// How long those updates are given to arrive: twice the half seconds
    /// they are set at, and the latency of a live grid besides.
    const UPDATES_WITHIN: Duration = Duration::from_secs(60);

    /// A one-viewer stage.
    fn stage(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
    }

    /// The probe's cloud for the source `emitter`, if it simulates one.
    async fn cloud_of(
        alpha: &Viewer,
        emitter: sl_proto::Uuid,
    ) -> Result<Option<ParticleCloudReadout>, BodyError> {
        Ok(alpha
            .particles()
            .await?
            .clouds
            .into_iter()
            .find(|cloud| cloud.full_id == emitter))
    }

    /// The count the emitter's floating text shows, once it shows one.
    async fn shown_count(prim: &WorldHandle) -> Result<Option<u32>, BodyError> {
        Ok(prim
            .node()
            .await?
            .hover_text
            .and_then(|text| text.trim().parse().ok()))
    }

    /// Wait until the emitter's text has counted [`UPDATES`] past where it
    /// stood when this was called — or past nothing, when it showed none.
    async fn updates_arrive(prim: &WorldHandle) -> Result<(u32, u32), BodyError> {
        let from = shown_count(prim).await?.unwrap_or(0);
        let wanted = from.saturating_add(UPDATES);
        let mut last = from;
        let counted = tokio::time::timeout(UPDATES_WITHIN, async {
            loop {
                if let Some(now) = shown_count(prim).await? {
                    last = now;
                    if now >= wanted {
                        return Ok::<u32, BodyError>(now);
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match counted {
            Ok(counted) => Ok((from, counted?)),
            Err(_elapsed) => Err(format!(
                "the emitter's text counted from {from} to {last}, not to {wanted}: the grid \
                 sent too few updates to judge the stream by"
            )
            .into()),
        }
    }

    /// With the Build window open on the emitter: name it, write its script,
    /// wait for the save to compile it, and close the editor and the window.
    async fn make_it_emit(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
    ) -> Result<(), BodyError> {
        let _name = objects::name_it(stage, alpha, build, EMITTER).await?;
        objects::write_a_script(alpha, build, EMITTER_SCRIPT).await?;
        let editor = objects::the_new_script_editor(alpha);
        let saved = editor.get(Locator::role(Role::Text).name_key("script-status-saved"));
        let _compiled = alpha
            .expect(&saved)
            .timeout(COMPILED_WITHIN)
            .to_be_visible()
            .await?;
        let _closed = editor.button_key("floater-chrome-close").click().await?;
        let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
        alpha.press("Escape").await?;
        alpha.press("Escape").await?;
        alpha.press("Ctrl+B").await?;
        let _hidden = alpha.expect(build).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// Watch the emitter's stream through [`UPDATES`] object updates: the
    /// probe must show the same cloud before and after, drawn, never emptied
    /// and never restarted, and drawing frames all along. Then touch it,
    /// which stops the stream, and wait for its cloud to be retired.
    async fn the_stream_holds_and_stops(
        alpha: &Viewer,
        emitter: sl_proto::Uuid,
        prim: &WorldHandle,
    ) -> Result<(), BodyError> {
        let _drawn = alpha
            .expect_state(Probe::Particles)
            .at("/clouds")
            .timeout(WAIT)
            .to_include(json!([{"full_id": emitter, "shown": true}]))
            .await?;
        let before = cloud_of(alpha, emitter)
            .await?
            .ok_or("the emitter's cloud went as soon as it was drawn")?;
        let (from, to) = updates_arrive(prim).await?;
        let after = cloud_of(alpha, emitter)
            .await?
            .ok_or_else(|| format!("the emitter's cloud was retired mid-stream: {before:?}"))?;
        tracing::info!(from, to, ?before, ?after, "the stream through its updates");
        if after.cloud != before.cloud {
            return Err(format!(
                "the emitter's cloud was seeded again over {} updates: {before:?} became \
                 {after:?}",
                to.saturating_sub(from)
            )
            .into());
        }
        if after.emptied != 0 || after.restarts != 0 || !after.shown || after.live == 0 {
            return Err(format!(
                "the emitter's steady stream flickered over {} updates: {after:?}",
                to.saturating_sub(from)
            )
            .into());
        }
        if after.shown_frames <= before.shown_frames {
            return Err(
                format!("the emitter's cloud drew no frames: {before:?}, then {after:?}").into(),
            );
        }

        let _touched = prim.touch().await?;
        // The script heard the touch, and stopped the stream, once it says so.
        let _heard = alpha
            .expect_chat()
            .from(EMITTER)
            .timeout(WAIT)
            .to_contain(STOPPED)
            .await?;
        let retired = tokio::time::timeout(WAIT, async {
            loop {
                if cloud_of(alpha, emitter).await?.is_none() {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        match retired {
            Ok(retired) => retired?,
            Err(_elapsed) => {
                return Err(format!(
                    "the stopped emitter still has its cloud: {:?}",
                    cloud_of(alpha, emitter).await?
                )
                .into());
            }
        }
        let _kept = alpha
            .expect_world(prim)
            .timeout(WAIT)
            .to_be_attached()
            .await?;
        Ok(())
    }

    /// A rezzed prim's script starts a steady particle stream and keeps
    /// changing its floating text (`SL_E2E_GRID=opensim|aditi`; the fake
    /// grid runs no scripts written in the viewer). Over a dozen object
    /// updates that each repeat the particle system, the viewer keeps one
    /// cloud for it, drawn every frame, never emptied and never restarted; a
    /// touch stops the stream with `llParticleSystem([])`, and its cloud is
    /// retired while the prim stays. The prim is deleted also when a check
    /// failed.
    #[sl_e2e::stage_test]
    fn a_steady_particle_stream_holds_through_its_updates_and_stops_when_told()
    -> Result<(), TestError> {
        stage("particle_emitter")
            .needs(Need::LiveGrid(
                "a script that runs llParticleSystem (the fake grid runs none written in the viewer)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let emitter = objects::the_selected_prim(alpha).await?;
                let prim = alpha
                    .world()
                    .locator(WorldLocator::full_id(emitter))
                    .timeout(WAIT);
                let streamed: Result<(), BodyError> = async {
                    make_it_emit(stage, alpha, &build).await?;
                    the_stream_holds_and_stops(alpha, emitter, &prim).await
                }
                .await;

                // Deleted however the checks went, so that nothing is left
                // standing for the next run.
                if build.is_visible().await? {
                    alpha.press("Ctrl+B").await?;
                }
                objects::pie(alpha, &prim, &objects::DELETE).await?;
                let _deleted = alpha
                    .expect_world(&prim)
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                streamed
            })?;
        Ok(())
    }
}
