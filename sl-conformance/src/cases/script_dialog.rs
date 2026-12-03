//! Receive a scripted-object dialog (`llDialog`) and reply with a button choice.
//!
//! A script raises a menu on an avatar's viewer with `llDialog` (or a free-text
//! prompt with `llTextBox`): the simulator sends a `ScriptDialog` naming the
//! object, its owner, the prompt text, the button labels and a hidden negative
//! chat channel. The avatar answers by chatting the chosen button's label on
//! that channel — a `ScriptDialogReply` — which the script hears on its
//! `llListen`. This case exercises both edges: it answers a menu with
//! [`Command::ReplyScriptDialog`] choosing the first button, after asserting
//! the parse (the object, its hidden channel, its buttons), and waits for the
//! script to say who chose what — the reply's only observer is the script's
//! own `listen`, so a script that reports is what makes the reply checkable.
//!
//! `1av`, every grid, on a menu the case provokes itself. On the live grids it
//! rezzes a cube and saves into it a script that, as it starts, menus its
//! owner with Red, Green and Blue on a fixed hidden channel and says what its
//! owner chose; the cube is derezzed at the end. It used to wait for a
//! hand-loaded OpenSim prim that lived nowhere in git, and recorded `partial`
//! on Second Life where there was none. Planting its own fixture makes the run
//! the same on every grid, and needs only what every rezzing case needs: a
//! parcel that lets the avatar build (the fixtures' build location).
//!
//! On both fake grids the avatar starts in the scripts scene
//! ([`crate::fake::SCRIPTS_REGION`]) beside its dialog prim, which menus
//! whoever touches it with the same three buttons. The case touches it, so the
//! dialog it answers is one it provoked, and the touch path is covered there.

use std::time::Duration;

use sl_client_tokio::{
    ChatSource, Command, Event, ObjectKey, ScopedObjectId, ScriptDialog as ScriptDialogEvent,
    Vector,
};
use sl_fake_grid::fixtures::scripts_scene;

use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::registry::{GridTest, TestFuture};
use crate::support::{
    REGION_TIMEOUT, REPLY_TIMEOUT, check, check_eq, count_metric, derez_to_trash, is_opensim,
    plant_scripted_cube, secs_metric, wait_for_saved_script, waiting_for,
};

/// The OpenSim start location: the "Default Region" (1000,1000), centred,
/// where the avatar may build. On Second Life the avatar keeps `"last"` (a
/// named OpenSim region is meaningless there), and the fixtures' build
/// location says where to rez.
const OPENSIM_START: &str = "uri:Default Region&128&128&30";

/// The fake grids' start location: the scripts scene, a couple of metres in
/// front of its dialog prim.
const FAKE_START: &str = "uri:Fake Region Scripts&122&130&26";

/// The buttons both menus offer: the scripts scene's dialog prim and the
/// fixture the live grids' run plants.
const BUTTONS: [&str; 3] = ["Red", "Green", "Blue"];

/// How long the fake grids' run watches for the menu after its touch.
const DIALOG_WINDOW: Duration = Duration::from_secs(30);

/// How long the live grids' run waits for each step of planting its own
/// fixture: the cube, the new script, the saved source and the menu.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// The hidden channel the fixture script menus on and listens to.
const FIXTURE_CHANNEL: i32 = -7171;

/// The fixture script the live grids' run saves into its cube: as it starts it
/// menus its owner with [`BUTTONS`] on [`FIXTURE_CHANNEL`], and it tells its
/// owner what its owner chose, in the form the scripts scene's dialog prim
/// uses (`<name> chose <button>`).
const FIXTURE_SOURCE: &str = "default\n{\n    state_entry()\n    {\n        \
    llListen(-7171, \"\", llGetOwner(), \"\");\n        \
    llDialog(llGetOwner(), \"sl-conformance script-dialog\", \
    [\"Red\", \"Green\", \"Blue\"], -7171);\n    }\n\n    \
    listen(integer channel, string name, key id, string message)\n    {\n        \
    llOwnerSay(name + \" chose \" + message);\n    }\n}\n";

/// Receives a scripted-object dialog and replies with a button choice, and
/// hears the script report the choice.
#[derive(Debug)]
pub struct ScriptDialog;

impl GridTest for ScriptDialog {
    fn name(&self) -> &'static str {
        "script-dialog"
    }

    fn description(&self) -> &'static str {
        "Receive a script dialog and reply"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Opensim, Grid::Aditi, Grid::FakeSl, Grid::FakeOpensim]
    }

    fn rezzes_objects(&self) -> bool {
        true
    }

    fn start_location(&self, grid: Grid) -> &'static str {
        if is_opensim(grid) {
            OPENSIM_START
        } else if grid.is_fake() {
            FAKE_START
        } else {
            "last"
        }
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            let grid = ctx.grid();
            if grid.is_fake() {
                return run_fake(ctx).await;
            }

            run_planted(ctx).await
        })
    }
}

/// The live grids' run: rez a cube, save [`FIXTURE_SOURCE`] into it, answer
/// the menu it raises with its first button, hear its script say who chose
/// it, and derez the cube.
async fn run_planted(ctx: &mut TestContext) -> Result<(), TestFailure> {
    let grid = ctx.grid();
    let build_position = ctx.build_position();
    let session = ctx.primary();
    let planted =
        plant_scripted_cube(session, grid, build_position, FIXTURE_SOURCE, STEP_TIMEOUT).await?;
    let started = std::time::Instant::now();
    let dialog = wait_for_saved_script(session, STEP_TIMEOUT, "the dialog", |event| match event {
        Event::ScriptDialog(dialog) => Some((**dialog).clone()),
        _ => None,
    })
    .await?;
    let dialog_rtt = started.elapsed();
    check_eq("dialog object", &dialog.object_id, &planted.cube.full_id)?;
    check(
        !dialog.is_text_box(),
        "the fixture script raised a text box",
    )?;
    check_eq("dialog channel", &dialog.chat_channel.0, &FIXTURE_CHANNEL)?;
    let buttons: Vec<&str> = dialog.buttons.iter().map(String::as_str).collect();
    check_eq("dialog buttons", &buttons.as_slice(), &BUTTONS.as_slice())?;
    let chosen = answer_first_button(session, &dialog).await?;
    let answer = hear_choice(session, planted.cube.full_id, &chosen).await?;
    derez_to_trash(session, &planted, STEP_TIMEOUT).await?;
    record(ctx, &dialog, dialog_rtt, chosen, answer);
    Ok(())
}

/// The fake grids' run: touch the scripts scene's dialog prim, answer the menu
/// it raises with its first button and hear its script say who chose it.
async fn run_fake(ctx: &mut TestContext) -> Result<(), TestFailure> {
    let prim = scripts_scene::key(scripts_scene::DIALOG)
        .ok_or_else(|| TestFailure::State("the scripts scene names no dialog prim".to_owned()))?;
    let session = ctx.primary();
    session.wait_for_region(REGION_TIMEOUT).await?;
    let local_id: ScopedObjectId = session
        .wait_for(REGION_TIMEOUT, |event| match event {
            Event::ObjectAdded(object) if object.full_id == prim => Some(object.scoped_id()),
            _ => None,
        })
        .await?;
    let started = std::time::Instant::now();
    let origin = Vector {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    session
        .send(Command::GrabObject {
            local_id,
            grab_offset: origin,
            surface: None,
        })
        .await?;
    session
        .send(Command::DegrabObject {
            local_id,
            surface: None,
        })
        .await?;
    let dialog = session
        .wait_for(DIALOG_WINDOW, |event| match event {
            Event::ScriptDialog(dialog) => Some((**dialog).clone()),
            _ => None,
        })
        .await?;
    let dialog_rtt = started.elapsed();
    check_eq("dialog object", &dialog.object_id, &prim)?;
    check_eq(
        "dialog object name",
        &dialog.object_name.as_str(),
        &scripts_scene::DIALOG,
    )?;
    check(!dialog.is_text_box(), "the dialog prim raised a text box")?;
    let buttons: Vec<&str> = dialog.buttons.iter().map(String::as_str).collect();
    check_eq("dialog buttons", &buttons.as_slice(), &BUTTONS.as_slice())?;
    let chosen = answer_first_button(session, &dialog).await?;
    let answer = hear_choice(session, prim, &chosen).await?;
    record(ctx, &dialog, dialog_rtt, chosen, answer);
    Ok(())
}

/// Answers `dialog` with its first button, as a viewer does when that button is
/// clicked, and returns the button's label.
async fn answer_first_button(
    session: &Session,
    dialog: &ScriptDialogEvent,
) -> Result<String, TestFailure> {
    let chosen =
        dialog.buttons.first().cloned().ok_or_else(|| {
            TestFailure::Assertion("the script dialog carried no buttons".to_owned())
        })?;
    session
        .send(Command::ReplyScriptDialog {
            object_id: dialog.object_id,
            chat_channel: dialog.chat_channel,
            button_index: 0,
            button_label: chosen.clone(),
        })
        .await?;
    Ok(chosen)
}

/// Waits for `prim`'s script to say who chose `chosen` — the observer a
/// dialog reply has, its script's own `listen` — and returns the line.
async fn hear_choice(
    session: &mut Session,
    prim: ObjectKey,
    chosen: &str,
) -> Result<String, TestFailure> {
    let said = format!(" chose {chosen}");
    session
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::ChatReceived(chat)
                if chat.source == ChatSource::Object(prim) && chat.message.ends_with(&said) =>
            {
                Some(chat.message.clone())
            }
            _ => None,
        })
        .await
        .map_err(|failure| waiting_for("the script's answer", failure))
}

/// Records what the dialog was and how it was answered.
fn record(
    ctx: &mut TestContext,
    dialog: &ScriptDialogEvent,
    dialog_rtt: Duration,
    chosen: String,
    answer: String,
) {
    let metrics = ctx.metrics();
    metrics.set_timing(&secs_metric("dialog_rtt"), dialog_rtt.as_secs_f64());
    metrics.set("object_id", dialog.object_id.to_string());
    metrics.set("object_name", dialog.object_name.clone());
    metrics.set("chat_channel", i64::from(dialog.chat_channel.0));
    metrics.set(&count_metric("buttons"), dialog.buttons.len().to_string());
    metrics.set("is_text_box", dialog.is_text_box());
    metrics.set("chosen_button", chosen);
    metrics.set("script_answer", answer);
}

#[cfg(test)]
mod tests {
    use super::{BUTTONS, FAKE_START, FIXTURE_CHANNEL, FIXTURE_SOURCE};
    use sl_lsl_runtime::{Dialect, compile_for};

    /// The fixture script compiles as both live grids' compilers do, so a
    /// refused save on either is the grid's doing, not a typo here.
    #[test]
    fn the_fixture_script_compiles_on_both_grids() {
        for dialect in [Dialect::SecondLife, Dialect::OpenSim] {
            assert!(
                compile_for(FIXTURE_SOURCE, dialect).is_ok(),
                "the fixture script does not compile as {dialect:?}: {:?}",
                compile_for(FIXTURE_SOURCE, dialect).err()
            );
        }
    }

    /// The fixture script menus on the channel and with the buttons the case
    /// asserts, so the two cannot drift apart.
    #[test]
    fn the_fixture_script_offers_what_the_case_expects() {
        assert!(
            FIXTURE_SOURCE.contains(&format!("llListen({FIXTURE_CHANNEL},"))
                && FIXTURE_SOURCE.contains(&format!("], {FIXTURE_CHANNEL});")),
            "the fixture script does not use channel {FIXTURE_CHANNEL}"
        );
        let quoted: Vec<String> = BUTTONS
            .iter()
            .map(|button| format!("\"{button}\""))
            .collect();
        assert!(
            FIXTURE_SOURCE.contains(&format!("[{}]", quoted.join(", "))),
            "the fixture script does not offer {BUTTONS:?}"
        );
    }

    /// The fake start location names the region the harness holds the scripts
    /// scene in, at the dialog prim's end of the row.
    #[test]
    fn the_fake_start_is_the_scripts_region() {
        assert!(
            FAKE_START.starts_with(&format!("uri:{}&", crate::fake::SCRIPTS_REGION)),
            "{FAKE_START} is not in {}",
            crate::fake::SCRIPTS_REGION
        );
    }
}
