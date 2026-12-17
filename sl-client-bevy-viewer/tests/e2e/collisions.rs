//! End-to-end tests for collision sounds on a live grid
//! ([[test-e2e-live-collision-sounds]]): two physical prims meet, the grid
//! triggers a material collision sound for it, and the viewer plays what the
//! grid triggered, once each, and none of it while collision sounds are
//! switched off. The reference viewer makes no collision sound of its own: a
//! simulator sends each as a `SoundTrigger` naming one of the material-pair
//! sounds, and `process_sound_trigger` drops those while
//! `EnableCollisionSounds` is off.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{LogEntry, LogStream, WorldLocator};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_viewer_audio::world_sounds::{COLLISION_SOUNDS, SETTING_COLLISION_SOUNDS};
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long a change may take to reach the viewer's state.
    const WAIT: Duration = Duration::from_secs(30);

    /// How long a script is given to compile once saved.
    const COMPILED_WITHIN: Duration = Duration::from_secs(120);

    /// How long a dropped prim is given to fall, land and come to rest, and
    /// the grid's collision sounds for it to arrive.
    const SETTLE: Duration = Duration::from_secs(6);

    /// The name of the prim that lies on the ground (with the run's stamp).
    const FLOOR: &str = "Collision Floor";

    /// The name of the prim that is dropped onto it.
    const DROPPED: &str = "Collision Drop";

    /// The floor's script: it flattens the prim into a slab four metres
    /// square, so that a prim dropped onto its middle lands on it and not
    /// beside it on the ground, whose collision sound (on OpenSim) is no
    /// material pair's; and it makes it physical, so that both prims that
    /// meet are, as a viewer that found contacts for itself among the
    /// physical prims it moves would need them to be.
    const FLOOR_SCRIPT: &str = "default { state_entry() { llSetScale(<4.0, 4.0, 0.2>); \
        llSetStatus(STATUS_PHYSICS, TRUE); } }";

    /// The dropped prim's script, one line, as the editor is typed into key by
    /// key. Saving it lifts the prim three metres and makes it physical, so
    /// it drops onto the floor; every touch throws it up again, as high, with
    /// an impulse of 7.7 m/s, and it says which drop it was. It stays
    /// physical throughout: OpenSim plays a collision sound only for a
    /// contact that starts, and a prim whose physics is switched off and on
    /// while it lies on the floor keeps the floor among what it touched, so
    /// that it lands on it again in silence. Landing at 7.7 m/s is past the
    /// 4 m/s at which OpenSim's collision sound plays at full volume.
    const DROPPED_SCRIPT: &str = "integer drops; dropped() { \
        llOwnerSay(\"dropped \" + (string)(++drops)); } default { state_entry() { \
        llSetPos(llGetPos() + <0.0, 0.0, 3.0>); llSetStatus(STATUS_PHYSICS, TRUE); dropped(); } \
        touch_start(integer touched) { llApplyImpulse(<0.0, 0.0, llGetMass() * 7.7>, FALSE); \
        dropped(); } }";

    /// A one-viewer stage.
    fn stage(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
    }

    /// Whether a logged `SoundTrigger` names a material collision sound.
    fn is_collision_trigger(entry: &LogEntry) -> bool {
        entry.kind == "SoundTrigger"
            && COLLISION_SOUNDS
                .iter()
                .any(|sound| entry.detail.contains(&sound.to_string()))
    }

    /// What the viewer's log holds of collision sounds: the grid's triggers,
    /// those of them that were the two prims', and the sounds it queued.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct Heard {
        /// Collision sounds the grid triggered, whoever's.
        triggered: usize,
        /// Those that were the stage's own prims'.
        ours: usize,
        /// Collision sounds the viewer queued to play.
        queued: usize,
    }

    impl Heard {
        /// What was heard since `before`.
        const fn since(self, before: Self) -> Self {
            Self {
                triggered: self.triggered.saturating_sub(before.triggered),
                ours: self.ours.saturating_sub(before.ours),
                queued: self.queued.saturating_sub(before.queued),
            }
        }
    }

    /// Count the collision sounds in the viewer's log from its start.
    async fn heard(alpha: &Viewer, prims: [sl_proto::Uuid; 2]) -> Result<Heard, BodyError> {
        let entries = alpha
            .events_from_start()
            .read(&[LogStream::Event, LogStream::Sound])
            .await?;
        let ids = prims.map(|prim| prim.to_string());
        let mut count = Heard::default();
        for entry in &entries {
            if entry.stream == LogStream::Sound && entry.kind == "collision_sound" {
                count.queued = count.queued.saturating_add(1);
            } else if is_collision_trigger(entry) {
                count.triggered = count.triggered.saturating_add(1);
                if ids.iter().any(|id| entry.detail.contains(id.as_str())) {
                    count.ours = count.ours.saturating_add(1);
                }
            }
        }
        Ok(count)
    }

    /// With the Build window open on a prim just rezzed: name it, write
    /// `script` into it, wait for the save to compile it and close the
    /// editor, leaving the Build window open.
    async fn script_it(
        stage: &Stage,
        alpha: &Viewer,
        build: &UiLocator,
        name: &str,
        script: &str,
    ) -> Result<(), BodyError> {
        let _name = objects::name_it(stage, alpha, build, name).await?;
        objects::write_a_script(alpha, build, script).await?;
        let editor = objects::the_new_script_editor(alpha);
        let saved = editor.get(
            sl_automation_proto::Locator::role(sl_automation_proto::Role::Text)
                .name_key("script-status-saved"),
        );
        let _compiled = alpha
            .expect(&saved)
            .timeout(COMPILED_WITHIN)
            .to_be_visible()
            .await?;
        let _closed = editor.button_key("floater-chrome-close").click().await?;
        let _gone = alpha.expect(&editor).timeout(WAIT).to_be_hidden().await?;
        Ok(())
    }

    /// Touch the dropped prim, which lifts and drops it again, wait for it
    /// to say it was drop `drop` and for it to come to rest, and return what
    /// was heard of collision sounds meanwhile.
    async fn drop_it(
        alpha: &Viewer,
        prims: [sl_proto::Uuid; 2],
        dropped: &WorldHandle,
        drop: u32,
    ) -> Result<Heard, BodyError> {
        let before = heard(alpha, prims).await?;
        let _touched = dropped.touch().await?;
        let _said = alpha
            .expect_chat()
            .from(DROPPED)
            .timeout(WAIT)
            .to_contain(&format!("dropped {drop}"))
            .await?;
        tokio::time::sleep(SETTLE).await;
        Ok(heard(alpha, prims).await?.since(before))
    }

    /// Drop the prim once with collision sounds on and once with them off.
    /// With them on, the grid must have triggered a collision sound for the
    /// two prims and the viewer must have queued exactly the collision
    /// sounds the grid triggered: none of its own, none left out. With them
    /// off, the grid still triggers and the viewer queues none.
    async fn the_grids_sounds_are_played(
        alpha: &Viewer,
        prims: [sl_proto::Uuid; 2],
        dropped: &WorldHandle,
    ) -> Result<(), BodyError> {
        let on = drop_it(alpha, prims, dropped, 2).await?;
        tracing::info!(?on, "a drop with collision sounds on");
        if on.ours == 0 {
            return Err(format!(
                "the grid triggered no collision sound for the dropped prim: {on:?}"
            )
            .into());
        }
        if on.queued != on.triggered {
            return Err(format!(
                "the viewer queued {} collision sounds where the grid triggered {}: {on:?}",
                on.queued, on.triggered
            )
            .into());
        }

        let _off = alpha
            .set_setting(SETTING_COLLISION_SOUNDS, json!(false))
            .await?;
        let off = drop_it(alpha, prims, dropped, 3).await;
        let _on = alpha
            .set_setting(SETTING_COLLISION_SOUNDS, json!(true))
            .await?;
        let off = off?;
        tracing::info!(?off, "a drop with collision sounds off");
        if off.ours == 0 {
            return Err(format!(
                "the grid triggered no collision sound for the second drop: {off:?}"
            )
            .into());
        }
        if off.queued != 0 {
            return Err(format!(
                "the viewer queued {} collision sounds with collision sounds off: {off:?}",
                off.queued
            )
            .into());
        }
        Ok(())
    }

    /// Delete the prim `prim` from its pie, and wait for it to go.
    async fn delete(alpha: &Viewer, prim: &WorldHandle) -> Result<(), BodyError> {
        objects::pie(alpha, prim, &objects::DELETE).await?;
        let _deleted = alpha
            .expect_world(prim)
            .timeout(WAIT)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// Two physical prims meet on a live grid (`SL_E2E_GRID=opensim|aditi`;
    /// the fake grid runs no scripts written in the viewer and has no
    /// physics): one lies on the ground, the other is rezzed on it and
    /// dropped onto it from three metres. The grid triggers a material
    /// collision sound; the viewer queues each collision sound the grid
    /// triggers, once, and none of its own, and with collision sounds off it
    /// queues none. Both prims are deleted also when a check failed.
    #[sl_e2e::stage_test]
    fn two_physical_prims_meeting_sound_as_the_grid_triggers_it() -> Result<(), TestError> {
        stage("collision_sounds")
            .needs(Need::LiveGrid(
                "physics and scripts written in the viewer (the fake grid has neither)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                objects::arrived(alpha).await?;
                sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let floor_id = objects::the_selected_prim(alpha).await?;
                let floor = alpha
                    .world()
                    .locator(WorldLocator::full_id(floor_id))
                    .timeout(WAIT);
                let mut dropped = None;
                let sounded: Result<(), BodyError> = async {
                    script_it(stage, alpha, &build, FLOOR, FLOOR_SCRIPT).await?;
                    let _on_it =
                        objects::place_a_prim(stage, alpha, &build, Some(floor_id)).await?;
                    let dropped_id = objects::the_selected_prim(alpha).await?;
                    let handle = alpha
                        .world()
                        .locator(WorldLocator::full_id(dropped_id))
                        .timeout(WAIT);
                    dropped = Some(handle.clone());
                    script_it(stage, alpha, &build, DROPPED, DROPPED_SCRIPT).await?;
                    alpha.press("Escape").await?;
                    alpha.press("Escape").await?;
                    alpha.press("Ctrl+B").await?;
                    let _hidden = alpha.expect(&build).timeout(WAIT).to_be_hidden().await?;
                    // Saving the script dropped it the first time.
                    let _said = alpha
                        .expect_chat()
                        .from(DROPPED)
                        .timeout(WAIT)
                        .to_contain("dropped 1")
                        .await?;
                    tokio::time::sleep(SETTLE).await;
                    the_grids_sounds_are_played(alpha, [floor_id, dropped_id], &handle).await
                }
                .await;

                // Deleted however the checks went, so that nothing is left
                // standing for the next run.
                if build.is_visible().await? {
                    alpha.press("Ctrl+B").await?;
                }
                if let Some(dropped) = &dropped {
                    delete(alpha, dropped).await?;
                }
                delete(alpha, &floor).await?;
                sounded
            })?;
        Ok(())
    }
}
