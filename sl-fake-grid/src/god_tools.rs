//! What a god does with its tools: kicks, freezes and unfreezes an avatar
//! (`GodKickUser`, over UDP or the `UntrustedSimulatorMessage` capability),
//! forces a parcel's owner (`ParcelGodForceOwner`) and marks a parcel as
//! content (`ParcelGodMarkAsContent`). A god's forced object owner
//! (`ObjectOwner` naming an agent) is an object edit, answered in
//! [`crate::object_edits`].
//!
//! Measured by the `god-tools` census on the local OpenSim (2026-10-18,
//! `book/src/gridspec/estate.md` § God tools), and ported from OpenSim's
//! `GodsModule.KickUser` and `LandManagementModule`:
//!
//! - **A god** is an administrator to OpenSim's permission checks
//!   ([`GodMode::is_administrator`]): an account of user level 200 and up, or
//!   the region's owner, **whether or not it is in god mode**. Only the mark
//!   as content asks for god mode ([`GodMode::in_god_mode`]).
//! - **A kick, a freeze, an unfreeze**: from somebody who is no god, nothing.
//!   A god's reaches an avatar whose current god level is below the god's own
//!   (at least 200; [`GodMode::kick_level`]); one that does not is refused to
//!   its target in an agent alert, `/Kick from {god's id} ignored, kick
//!   reason: {reason}`. A god does not act on itself. A kick sends the target
//!   `KickUser` with the reason and closes it; a freeze and an unfreeze tell
//!   the target the reason and the god "User Frozen" or "User Unfrozen", each
//!   in an agent alert. The all-agents id acts on every avatar in the region
//!   but the god, each as above.
//! - **A forced parcel owner**, by a god: the parcel is the named agent's,
//!   with no group and off the market and search, and the god is sent its
//!   record; every viewer's overlay changes. Nobody else is told.
//! - **A mark as content**, by a god in god mode: OpenSim's "check ini files"
//!   alert, the fake grid having no default owner for god-marked land, and the
//!   parcel unchanged. Anybody else is refused as the grid refuses
//!   ([`ImitatedGrid::mark_content_refusal`]).
//!
//! Second Life's god side is unmeasured: no test account is a god there, and a
//! Second-Life-flavoured grid gives no account a god's rights
//! ([`PowersAnswer::Refused`](crate::god_powers::PowersAnswer::Refused)), so
//! every god tool does nothing there. A god's `GodlikeMessage`, its
//! `GodUpdateRegionInfo` and its `SimWideDeletes` do nothing on OpenSim either
//! (no handler, or one never subscribed), and nothing here answers them; nor a
//! god's delete of somebody's pick or classified (`PickGodDelete`,
//! `ClassifiedGodDelete`), which no OpenSim module subscribes to and which
//! Second Life does not carry out for a resident.
//!
//! [`ImitatedGrid::mark_content_refusal`]: crate::ImitatedGrid::mark_content_refusal

use std::sync::Arc;
use std::time::Instant;

use sl_proto::{AnyMessage, ServerEvent, SimSession};
use sl_types::key::AgentKey;
use sl_wire::messages::{GodKickUser, GodKickUserUserInfoBlock};
use uuid::Uuid;

use crate::driver::SharedSim;
use crate::god_powers::GodMode;
use crate::runtime::GridCore;
use crate::world::{OverlayViewer, RegionChange, SceneFixtures};

/// What OpenSim tells somebody not in god mode who marks a parcel as content
/// (`ClientOnParcelGodMark`, its spelling).
pub(crate) const NOT_PRIVILEGED: &str = "Request denied. You're not priviliged.";

/// What OpenSim tells a god who marks a parcel as content on a region with no
/// default owner for god-marked land configured.
const CHECK_INI_FILES: &str = "Please check ini files.\n[LandManagement] config section.";

/// What a god is told of its freeze.
const USER_FROZEN: &str = "User Frozen";

/// What a god is told of its unfreeze.
const USER_UNFROZEN: &str = "User Unfrozen";

/// The `KickFlags` of a kick.
const KICK: u32 = 0;

/// The `KickFlags` of a freeze.
const FREEZE: u32 = 1;

/// The `KickFlags` of an unfreeze.
const UNFREEZE: u32 = 2;

/// A god kick posted to the `UntrustedSimulatorMessage` capability, as the
/// UDP message the same kick arrives in, so one responder answers both roads.
#[must_use]
pub(crate) fn as_udp(request: &sl_wire::GodKickUserRequest) -> AnyMessage {
    let mut reason = request.reason.as_bytes().to_vec();
    reason.push(0);
    AnyMessage::GodKickUser(GodKickUser {
        user_info: GodKickUserUserInfoBlock {
            god_id: request.god.uuid(),
            god_session_id: request.god_session,
            agent_id: request.target,
            kick_flags: request.kick_flags,
            reason,
        },
    })
}

/// Answers a parcel god tool the session's agent sent, under the region's
/// lock, returning what the region's other sessions are told: a forced
/// owner's new overlay. Any other event is left alone.
pub(crate) fn answer_parcel_tool(
    world: &mut SceneFixtures,
    (mode, viewer): (GodMode, OverlayViewer<'_>),
    refusal: Option<&'static str>,
    sim: &mut SimSession,
    event: &ServerEvent,
    now: Instant,
) -> Vec<RegionChange> {
    match event {
        ServerEvent::ParcelGodForceOwner { local_id, owner } => {
            if !mode.is_administrator() {
                return Vec::new();
            }
            let Some(parcel) = world.parcel_mut(*local_id) else {
                return Vec::new();
            };
            parcel.owner = *owner;
            parcel.group = None;
            parcel.raw_parcel_flags &= !crate::land_sales::SALE_FLAGS;
            let record = parcel.clone();
            // The god alone is sent the record (`SendLandUpdateToClient`);
            // every viewer's overlay changes (`SendParcelOverlay`).
            sim.enqueue_parcel_properties(&record);
            crate::parcel_edits::resend_overlay(world, viewer, sim, now);
            vec![RegionChange::OverlayChanged]
        }
        ServerEvent::ParcelGodMarkAsContent { .. } => {
            let told = if mode.in_god_mode() {
                Some(CHECK_INI_FILES)
            } else {
                refusal
            };
            if let Some(text) = told
                && let Err(error) = sim.send_alert_message(text, &[], &[], now)
            {
                tracing::warn!("answering a parcel's mark as content failed: {error}");
            }
            Vec::new()
        }
        _other => Vec::new(),
    }
}

/// One god kick, freeze or unfreeze, as the responder reads it off either
/// road.
#[derive(Debug, Clone)]
struct Kick {
    /// The god it names.
    god: AgentKey,
    /// The god's session it names.
    god_session: Uuid,
    /// The avatar acted on, or [`sl_wire::ALL_AGENTS`].
    target: Uuid,
    /// What to do.
    flags: u32,
    /// The reason, without the UDP message's trailing NUL.
    reason: String,
}

/// The god kick `event` carries, if it is one.
fn kick_of(event: &ServerEvent) -> Option<Kick> {
    let ServerEvent::ClientMessage(message) = event else {
        return None;
    };
    let AnyMessage::GodKickUser(kick) = &**message else {
        return None;
    };
    let info = &kick.user_info;
    let reason = info.reason.strip_suffix(&[0]).unwrap_or(&info.reason);
    Some(Kick {
        god: AgentKey::from(info.god_id),
        god_session: info.god_session_id,
        target: info.agent_id,
        flags: info.kick_flags,
        reason: String::from_utf8_lossy(reason).into_owned(),
    })
}

/// Answers a god kick, freeze or unfreeze the session `shared` sent, where
/// `event` is one: OpenSim's `GodsModule.KickUser`. Runs on the session's
/// estate responder, outside its lock, since it touches other sessions.
pub(crate) async fn answer_kick(core: &Arc<GridCore>, shared: &SharedSim, event: &ServerEvent) {
    let Some(kick) = kick_of(event) else {
        return;
    };
    // The god named must be the sender, in its own session
    // (`HandleGodKickUser`; the capability checks the same of the god's
    // presence before it hands the kick on).
    let (agent, session, mode, region) = shared
        .with_state(|state| {
            (
                state.avatar.agent_id,
                state.sim.session_id(),
                state.god_mode,
                state.region,
            )
        })
        .await;
    if kick.god != agent || Some(kick.god_session) != session || !mode.is_administrator() {
        return;
    }
    let reach = mode.kick_level();
    if kick.target == sl_wire::ALL_AGENTS {
        for avatar in crate::estate_actions::everybody_in(core, region).await {
            let id = avatar.with_state(|state| state.avatar.agent_id).await;
            if id == agent {
                continue;
            }
            act(core, shared, &avatar, id, reach, &kick).await;
        }
        return;
    }
    let target = AgentKey::from(kick.target);
    // An avatar elsewhere on the grid OpenSim passes the kick to as an
    // instant message, which no grid region of the fake grid acts on.
    let Some(avatar) = crate::estate_actions::present_in(core, target, region).await else {
        tracing::debug!(%target, "a god kick named an avatar not in the region");
        return;
    };
    act(core, shared, &avatar, target, reach, &kick).await;
}

/// The god of `god` acts on `avatar` (agent `id`), its kicks reaching `reach`:
/// refused to an avatar at or above that level — the god itself too, in god
/// mode, as OpenSim looks at the level before it looks at who the target is —
/// and nothing done to the god itself otherwise.
async fn act(
    core: &Arc<GridCore>,
    god: &SharedSim,
    avatar: &SharedSim,
    id: AgentKey,
    reach: u8,
    kick: &Kick,
) {
    let level = avatar.with_state(|state| state.god_mode.level()).await;
    if reach <= level {
        refuse(avatar, kick.god, kick).await;
        return;
    }
    if id == kick.god {
        return;
    }
    match kick.flags {
        KICK => {
            let _in_world = crate::login_endpoint::kick(core, id, &kick.reason).await;
        }
        FREEZE | UNFREEZE => {
            let freeze = kick.flags == FREEZE;
            avatar
                .with_state(|state| {
                    state.frozen = freeze.then(crate::estate_actions::next_freeze);
                })
                .await;
            agent_alert(avatar, &kick.reason).await;
            agent_alert(god, if freeze { USER_FROZEN } else { USER_UNFROZEN }).await;
        }
        _other => {}
    }
}

/// Tells `avatar` that the kick of `god` did not reach it.
async fn refuse(avatar: &SharedSim, god: AgentKey, kick: &Kick) {
    agent_alert(
        avatar,
        &format!(
            "Kick from {} ignored, kick reason: {}",
            god.uuid(),
            kick.reason
        ),
    )
    .await;
}

/// Sends `text` to the agent of `shared` as OpenSim's `SendAlertToUser` does:
/// a non-modal agent alert, "/" before the text.
async fn agent_alert(shared: &SharedSim, text: &str) {
    let now = shared.now();
    let sent = shared
        .with_state(|state| {
            let agent = state.avatar.agent_id;
            state
                .sim
                .send_agent_alert_message(agent, false, &format!("/{text}"), now)
        })
        .await;
    if let Err(error) = sent {
        tracing::warn!("a god tool's alert failed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_proto::ServerEvent;

    use super::{FREEZE, Kick, as_udp, kick_of};
    use crate::god_powers::{GodMode, PowersAnswer};

    /// A kick posted to the capability reads back off the UDP form whole,
    /// its reason without the NUL the UDP message carries.
    #[test]
    fn a_posted_kick_reads_as_its_udp_twin() -> Result<(), String> {
        let request = sl_wire::GodKickUserRequest {
            god: sl_types::key::AgentKey::from(uuid::Uuid::from_u128(1)),
            god_session: uuid::Uuid::from_u128(2),
            target: uuid::Uuid::from_u128(3),
            kick_flags: FREEZE,
            reason: "census".to_owned(),
        };
        let event = ServerEvent::ClientMessage(Box::new(as_udp(&request)));
        let Some(Kick {
            god,
            god_session,
            target,
            flags,
            reason,
        }) = kick_of(&event)
        else {
            return Err("no kick read".to_owned());
        };
        assert_eq!(
            (god, god_session, target, flags, reason.as_str()),
            (
                request.god,
                request.god_session,
                request.target,
                FREEZE,
                "census"
            )
        );
        assert!(
            kick_of(&ServerEvent::LoggedOut).is_none(),
            "another event is no kick"
        );
        Ok(())
    }

    /// OpenSim's god wars: a god's kick reaches an avatar below its level,
    /// out of god mode at 200; the estate owner in god mode does not reach a
    /// grid god in god mode, and does reach one out of it.
    #[test]
    fn a_kick_reaches_only_lesser_gods() {
        let grid_god = GodMode::at_login(PowersAnswer::ByRights, 250, false);
        let estate_owner = GodMode::at_login(PowersAnswer::ByRights, 0, true);
        let resident = GodMode::at_login(PowersAnswer::ByRights, 0, false);
        let in_mode = |mode: GodMode| GodMode {
            told: mode.rights,
            ..mode
        };
        assert!(grid_god.is_administrator() && !grid_god.in_god_mode());
        assert!(estate_owner.is_administrator());
        assert!(!resident.is_administrator());
        assert_eq!(grid_god.kick_level(), 200);
        assert!(grid_god.kick_level() > resident.level());
        assert!(in_mode(estate_owner).kick_level() <= in_mode(grid_god).level());
        assert!(in_mode(estate_owner).kick_level() > grid_god.level());
        assert!(!GodMode::at_login(PowersAnswer::Refused, 250, true).is_administrator());
    }
}
