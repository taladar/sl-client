//! Receive a scripted-object permission request (`llRequestPermissions`), grant
//! it, read the grant back from the mirror, then revoke it.
//!
//! A script asks the agent for LSL permissions with `llRequestPermissions`: the
//! simulator sends a `ScriptQuestion` naming the holding object, its script item,
//! the owner and the requested `PERMISSION_*` bitfield. The agent answers with a
//! `ScriptAnswerYes` granting a subset (an empty subset is an explicit deny), and
//! may later withdraw a grant with `RevokePermissions`. `sl-proto` keeps a
//! **local mirror** of what the agent answered — never a security boundary, the
//! simulator stays authoritative — readable through
//! [`Command::QueryScriptPermissions`], which the runtime answers by synthesizing
//! an [`Event::ScriptPermissionState`] snapshot (no wire traffic).
//!
//! This case exercises all three edges, on a fixture it brings itself: it
//! rezzes a cube, saves into it a script that asks its owner for
//! `PERMISSION_DEBIT` as it starts and says what it was granted, and answers
//! the `ScriptQuestion` that script raises. It asserts the parse (the cube, the
//! script item, exactly `DEBIT`), grants exactly the requested subset with
//! [`Command::AnswerScriptPermissions`], hears the script's own
//! `run_time_permissions` say it holds `DEBIT`, then queries the mirror and
//! asserts the grant is recorded (`Granted`, not `Denied`, carrying `DEBIT`).
//! It then revokes with [`Command::RevokeScriptPermissions`], queries once
//! more, and derezzes the cube.
//!
//! The revoke is faithful to the documented mirror policy: `RevokePermissions`
//! puts the full requested bitfield on the wire, but the mirror only *follows*
//! the animation bits (`TRIGGER_ANIMATION` / `OVERRIDE_ANIMATIONS`) — every other
//! permission, `DEBIT` among them, the simulator keeps enforcing, so the
//! conservative mirror leaves the grant in place. So after revoking `DEBIT` the
//! snapshot still shows the grant: the assertion records that server-enforced
//! behaviour rather than expecting a local clear.
//!
//! `1av`, every grid. A script asks only its owner for `DEBIT`, so no prim
//! already standing in a region can be relied on to ask this avatar; the case
//! used to wait for a hand-loaded OpenSim prim that lived nowhere in git, and
//! recorded `partial` on Second Life where there was none. Planting its own
//! fixture makes the run the same on every grid, and needs only what every
//! rezzing case needs: a parcel that lets the avatar build (the fixtures'
//! build location).

use std::time::Duration;

use sl_client_tokio::{ChatSource, Command, Event, InventoryKey, ObjectKey, ScriptPermissions};

use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::registry::{GridTest, TestFuture};
use crate::support::{
    REPLY_TIMEOUT, check_eq, derez_to_trash, is_opensim, plant_scripted_cube, secs_metric,
    wait_for_saved_script, waiting_for,
};

/// The OpenSim start location: the "Default Region" (1000,1000), centred,
/// where the avatar may build. On Second Life the avatar keeps `"last"` (a
/// named OpenSim region is meaningless there), and the fixtures' build
/// location says where to rez.
const OPENSIM_START: &str = "uri:Default Region&128&128&30";

/// How long the run waits for each step of planting its own fixture: the cube,
/// the new script, the saved source.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// The fixture script the run saves into its cube: it asks its owner for
/// `DEBIT` as it starts, and tells its owner what it was granted — wherever
/// the cube was rezzed, out of the range of a say.
const FIXTURE_SOURCE: &str = "default\n{\n    state_entry()\n    {\n        \
    llRequestPermissions(llGetOwner(), PERMISSION_DEBIT);\n    }\n\n    \
    run_time_permissions(integer granted)\n    {\n        \
    llOwnerSay(\"granted \" + (string)granted);\n    }\n}\n";

/// The line [`FIXTURE_SOURCE`] tells its owner once it holds `DEBIT` (`0x2`) alone.
const FIXTURE_GRANTED_LINE: &str = "granted 2";

/// Receives a scripted-object permission request, grants it, reads the grant back
/// from the mirror, then revokes it, confirming the circuit stays healthy.
///
/// Named `…Case` rather than `ScriptPermissions` to avoid clashing with the
/// [`ScriptPermissions`] flags type this case operates on.
#[expect(
    clippy::module_name_repetitions,
    reason = "the bare `ScriptPermissions` name is the flags type; the case struct needs a distinct name"
)]
#[derive(Debug)]
pub struct ScriptPermissionsCase;

impl GridTest for ScriptPermissionsCase {
    fn name(&self) -> &'static str {
        "script-permissions"
    }

    fn description(&self) -> &'static str {
        "Request, grant, and revoke script permissions"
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
        } else {
            "last"
        }
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(run_planted(ctx))
    }
}

/// One recorded grant flattened out of a queried
/// [`Event::ScriptPermissionState`] snapshot for the holder `(task_id, item_id)`,
/// or `None` when the mirror holds no entry for it.
struct MirroredGrant {
    /// The granted permission subset (empty when `denied`).
    permissions: ScriptPermissions,
    /// Whether the entry is an explicit deny rather than a grant.
    denied: bool,
}

/// Queries the session's script-permission mirror and returns the recorded grant
/// for `(task_id, item_id)`, or `None` if that holder is absent.
///
/// [`Command::QueryScriptPermissions`] is answered locally with a synthesized
/// [`Event::ScriptPermissionState`] snapshot — no wire round-trip — so the first
/// such event after the query is this query's answer.
async fn query_grant(
    session: &mut Session,
    task_id: ObjectKey,
    item_id: InventoryKey,
) -> Result<Option<MirroredGrant>, TestFailure> {
    session.send(Command::QueryScriptPermissions).await?;
    let state = session
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::ScriptPermissionState(state) => Some(state.clone()),
            _ => None,
        })
        .await?;
    Ok(state
        .grants
        .into_iter()
        .find(|grant| grant.task_id == task_id && grant.item_id == item_id)
        .map(|grant| MirroredGrant {
            permissions: grant.granted,
            denied: grant.denied,
        }))
}

/// The run: rez a cube, save [`FIXTURE_SOURCE`] into it, answer the
/// question it raises, hear it say it holds `DEBIT`, read the grant back from
/// the mirror, revoke it, and derez the cube.
async fn run_planted(ctx: &mut TestContext) -> Result<(), TestFailure> {
    let grid = ctx.grid();
    let build_position = ctx.build_position();
    let session = ctx.primary();
    let planted =
        plant_scripted_cube(session, grid, build_position, FIXTURE_SOURCE, STEP_TIMEOUT).await?;
    let started = std::time::Instant::now();
    let request =
        wait_for_saved_script(session, STEP_TIMEOUT, "the question", |event| match event {
            Event::ScriptPermissionRequest(request) => Some((**request).clone()),
            _ => None,
        })
        .await?;
    let request_rtt = started.elapsed();
    check_eq("question's prim", &request.task_id, &planted.cube.full_id)?;
    check_eq("question's script", &request.item_id, &planted.item)?;
    check_eq(
        "question's permissions",
        &request.permissions,
        &ScriptPermissions(ScriptPermissions::DEBIT),
    )?;
    session
        .send(Command::AnswerScriptPermissions {
            task_id: request.task_id,
            item_id: request.item_id,
            permissions: request.permissions,
            experience_id: request.experience_id,
        })
        .await?;
    let speaker = ChatSource::Object(planted.cube.full_id);
    let answer = session
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::ChatReceived(chat) if chat.source == speaker => Some(chat.message.clone()),
            _ => None,
        })
        .await
        .map_err(|failure| waiting_for("the script's answer", failure))?;
    check_eq(
        "the script's answer",
        &answer.as_str(),
        &FIXTURE_GRANTED_LINE,
    )?;
    let granted = query_grant(session, request.task_id, request.item_id)
        .await
        .map_err(|failure| waiting_for("the mirror after the grant", failure))?
        .ok_or_else(|| {
            TestFailure::Assertion(
                "the granted script permission was not recorded in the mirror".to_owned(),
            )
        })?;
    check_eq("mirrored deny", &granted.denied, &false)?;
    check_eq(
        "mirrored grant",
        &granted.permissions,
        &ScriptPermissions(ScriptPermissions::DEBIT),
    )?;
    session
        .send(Command::RevokeScriptPermissions {
            object_id: request.task_id,
            permissions: request.permissions,
        })
        .await?;
    let after_revoke = query_grant(session, request.task_id, request.item_id)
        .await
        .map_err(|failure| waiting_for("the mirror after the revoke", failure))?;
    let debit_retained = after_revoke
        .as_ref()
        .is_some_and(|grant| grant.permissions.contains(ScriptPermissions::DEBIT));
    check_eq(
        "DEBIT kept in the mirror after the revoke",
        &debit_retained,
        &true,
    )?;
    derez_to_trash(session, &planted, STEP_TIMEOUT).await?;
    let metrics = ctx.metrics();
    metrics.set_timing(&secs_metric("request_rtt"), request_rtt.as_secs_f64());
    metrics.set("task_id", request.task_id.to_string());
    metrics.set("item_id", request.item_id.uuid().to_string());
    metrics.set("object_name", request.object_name.clone());
    metrics.set("object_owner", request.object_owner.clone());
    metrics.set("requested_permissions", i64::from(request.permissions.0));
    metrics.set("granted_permissions", i64::from(granted.permissions.0));
    metrics.set("is_experience", request.experience_id.is_some());
    metrics.set("debit_retained_after_revoke", debit_retained);
    metrics.set("script_answer", answer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::FIXTURE_SOURCE;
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
}
