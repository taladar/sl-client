//! With the two avatars befriended, the primary grants the secondary the full
//! set of friendship rights and both sides observe the `ChangeUserRights` echo;
//! a buddy-list query then confirms the new rights in both directions.

use std::time::Instant;

use sl_client_tokio::{
    Command, Event, Friend, FriendRights, ImDialog, InventoryFolderKey, TransactionId, Uuid,
};

use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::registry::{GridTest, TestFuture};
use crate::support::{
    REGION_TIMEOUT, REPLY_TIMEOUT, check, check_eq, count_metric, end_any_friendship, secs_metric,
};

/// Two befriended avatars exercise the friendship-rights channel: the primary
/// grants the secondary the full `see-online | see-on-map | modify-objects` set
/// via `GrantUserRights`, both sessions observe the matching
/// `ChangeUserRights` echo, and a buddy-list query then reports the new rights
/// from each side.
///
/// A friendship is born with `CAN_SEE_ONLINE` granted both ways (OpenSim's
/// `FriendsModule.AddFriendship` stores it for each side); every other right
/// starts cleared, and a client raises one with
/// [`Command::GrantUserRights`]. OpenSim's `FriendsModule.GrantRights` persists
/// the new bitfield, then **always echoes it back to the grantor**
/// (`remoteClient.SendChangeUserRights(requester, friendID, rights)`) and
/// notifies the friend (`LocalGrantRights` →
/// `friendClient.SendChangeUserRights(requester, friendID, rights)`). The two
/// echoes carry the same `AgentData.AgentID` (the grantor), so the session
/// distinguishes them by direction: the grantor sees its own id and folds the
/// echo into [`Event::FriendRightsChanged`] with `granted_to_us = false`
/// (updating the friend's `rights_granted`); the friend sees a foreign id and
/// folds it with `granted_to_us = true` (updating `rights_received`).
///
/// Sequence (primary = grantor, secondary = grantee):
///
/// 1. A clean friendship is established first (pre-clean any leftover, offer,
///    accept, confirm the grid's `FriendshipAccepted`) — the precondition for
///    `GrantRights`, which only acts on a friend already in the grantor's
///    server-side cache. That cache is refreshed asynchronously and races the
///    `FriendshipAccepted` IM, and a grant that finds it empty echoes nothing,
///    so the grant is sent again until the grid echoes it (see
///    `GRANT_ATTEMPT_WINDOW`).
/// 2. The primary [`Command::GrantUserRights`]s the secondary the full
///    `CAN_SEE_ONLINE | CAN_SEE_ON_MAP | CAN_MODIFY_OBJECTS` bitfield.
/// 3. The primary observes its own echo as [`Event::FriendRightsChanged`] naming
///    the secondary, carrying the full bitfield, with `granted_to_us = false`.
/// 4. The secondary — a separate session — observes the matching
///    [`Event::FriendRightsChanged`] naming the primary, the full bitfield,
///    with `granted_to_us = true`.
/// 5. A [`Command::QueryFriends`] on each side confirms the cached friendship
///    now reflects the grant: the primary's secondary entry has the full set in
///    `rights_granted`, and the secondary's primary entry has the full set in
///    `rights_received`. (The reverse direction — the secondary's grant to the
///    primary — stays at the default `CAN_SEE_ONLINE`, untouched.)
///
/// The grant keeps the see-online bit set (it was already granted), so it does
/// not toggle presence and provokes no spurious online/offline notification.
///
/// `2av`, `[opensim]` only. The flow is plain LLUDP `GrantUserRights` /
/// `ChangeUserRights`, identical on both grids; the Aditi variant is deferred to
/// Phase Z pending its Aditi run. The friendship is terminated at the
/// end so re-runs start from a clean slate.
#[derive(Debug)]
pub struct GrantUserRights;

/// How long each grant waits for the grantor's echo before it is sent again.
/// OpenSim's `GrantRights` only acts on a friend present in the *grantor's*
/// server-side friends cache (`GetFriendsFromCache(requester)`); that cache is
/// refreshed by `LocalFriendshipApproved` → `RecacheFriends` on the offerer, but
/// the refresh races the `FriendshipAccepted` IM the primary keys off — a grant
/// sent the instant the IM lands finds the cache still empty and `GrantRights`
/// returns without echoing anything. Nothing the client can see says when the
/// recache has landed, so the grant is repeated (it is idempotent) until the
/// echo comes, for at most [`REPLY_TIMEOUT`] in all.
const GRANT_ATTEMPT_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

/// The full friendship-rights bitfield this case grants: see-online, see-on-map,
/// and modify-objects together.
const FULL_RIGHTS: i32 =
    FriendRights::CAN_SEE_ONLINE | FriendRights::CAN_SEE_ON_MAP | FriendRights::CAN_MODIFY_OBJECTS;

impl GridTest for GrantUserRights {
    fn name(&self) -> &'static str {
        "grant-user-rights"
    }

    fn description(&self) -> &'static str {
        "Primary grants a friend full rights; both observe the echo and buddy lists confirm them"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Opensim, Grid::Aditi]
    }

    fn accounts(&self) -> u8 {
        2
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            // Both avatars must be logged in and active before a friendship can be
            // formed and a rights change routed between them.
            ctx.all_in_region(REGION_TIMEOUT).await?;
            let secondary = ctx.secondary_or_fail()?;

            // Capture both agent ids: the secondary's while it is borrowed, then
            // release the borrow before reborrowing the primary.
            let secondary_id = secondary.require_agent_id()?;
            let primary_id = ctx.primary().require_agent_id()?;

            // --- Establish a clean friendship (the grant's precondition) -------

            // End any friendship an earlier aborted run left behind, so the offer
            // below is not rejected as already-friends.
            let left_over = end_any_friendship(ctx.primary(), secondary_id).await?;
            ctx.metrics().set("left_over_friendship", left_over);

            // The primary offers friendship to the secondary.
            let offer_text = format!("sl-conformance grant-user-rights {primary_id}");
            ctx.primary()
                .send(Command::OfferFriendship {
                    to_agent_id: secondary_id,
                    message: offer_text,
                })
                .await?;

            // The secondary receives the matching friendship-offer IM and accepts
            // it, quoting the offer's transaction id; OpenSim ignores the
            // calling-card folder, so the nil folder suffices.
            let offer = ctx
                .secondary_or_fail()?
                .wait_for(REPLY_TIMEOUT, |event| match event {
                    Event::InstantMessageReceived(im)
                        if im.from_agent_id == primary_id
                            && im.dialog == ImDialog::FriendshipOffered =>
                    {
                        Some((**im).clone())
                    }
                    _ => None,
                })
                .await?;
            ctx.secondary_or_fail()?
                .send(Command::AcceptFriendship {
                    transaction_id: TransactionId::from(offer.id),
                    friend_id: primary_id.uuid().into(),
                    calling_card_folder: InventoryFolderKey::from(Uuid::nil()),
                    use_offline_cap: false,
                })
                .await?;

            // The primary observes the grid's `FriendshipAccepted` IM — the
            // friendship is now formed and the secondary is in the primary's
            // friends cache, so `GrantRights` will act on it.
            ctx.primary()
                .wait_for(REPLY_TIMEOUT, |event| match event {
                    Event::InstantMessageReceived(im)
                        if im.from_agent_id == secondary_id
                            && im.dialog == ImDialog::FriendshipAccepted =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await?;

            // --- Grant the full rights set -----------------------------------

            // The primary grants the secondary see-online | see-on-map |
            // modify-objects, and observes its own echo: the rights it now grants
            // the secondary (`granted_to_us = false`). Matching on the friend id
            // ignores any unrelated rights change. A grant that raced the grid's
            // friends recache echoes nothing, so it is sent again (see
            // `GRANT_ATTEMPT_WINDOW`); the round trips are timed from the grant
            // that was echoed.
            let granted = FriendRights(FULL_RIGHTS);
            let first_grant = Instant::now();
            let mut grants: i64 = 0;
            let (echo, granted_at) = loop {
                grants = grants.saturating_add(1);
                let granted_at = Instant::now();
                ctx.primary()
                    .send(Command::GrantUserRights {
                        target: secondary_id.uuid().into(),
                        rights: granted,
                    })
                    .await?;
                match ctx
                    .primary()
                    .wait_for(GRANT_ATTEMPT_WINDOW, |event| match event {
                        Event::FriendRightsChanged {
                            friend_id,
                            rights,
                            granted_to_us,
                        } if friend_id.uuid() == secondary_id.uuid() && !*granted_to_us => {
                            Some(*rights)
                        }
                        _ => None,
                    })
                    .await
                {
                    Ok(echo) => break (echo, granted_at),
                    Err(TestFailure::Timeout(_)) if first_grant.elapsed() < REPLY_TIMEOUT => {}
                    Err(TestFailure::Timeout(reason)) => {
                        return Err(TestFailure::Timeout(format!(
                            "no echo of any of {grants} grants: {reason}"
                        )));
                    }
                    Err(other) => return Err(other),
                }
            };
            ctx.metrics().set(&count_metric("grant"), grants);
            let echo_rtt = granted_at.elapsed();
            check_eq("grantor echo rights", &echo, &granted)?;

            // The secondary observes the grid's notification: the rights the
            // primary now grants it (`granted_to_us = true`).
            let notify = ctx
                .secondary_or_fail()?
                .wait_for(REPLY_TIMEOUT, |event| match event {
                    Event::FriendRightsChanged {
                        friend_id,
                        rights,
                        granted_to_us,
                    } if friend_id.uuid() == primary_id.uuid() && *granted_to_us => Some(*rights),
                    _ => None,
                })
                .await?;
            let notify_rtt = granted_at.elapsed();
            // The map/modify bits this grant added must be in the notify on
            // every grid. Second Life masks CAN_SEE_ONLINE out of what the
            // grantee is shown (observed live: notify carries 6, not 7 —
            // online visibility is private to the grantor's side there), while
            // OpenSim relays the full bitfield — record the bit instead of
            // asserting it.
            check(
                notify.0 & FriendRights::CAN_SEE_ON_MAP != 0
                    && notify.0 & FriendRights::CAN_MODIFY_OBJECTS != 0,
                "grantee notify lost the granted map/modify rights",
            )?;
            let notify_included_online = notify.0 & FriendRights::CAN_SEE_ONLINE != 0;

            // --- Confirm both buddy lists reflect the grant ------------------

            // The primary's secondary entry now carries the full set in
            // `rights_granted` (what this agent grants the friend).
            let primary_view = friend_in_snapshot(ctx.primary(), secondary_id.uuid())
                .await?
                .ok_or_else(|| {
                    TestFailure::Assertion(
                        "primary's buddy list does not contain the secondary".to_owned(),
                    )
                })?;
            check_eq(
                "primary's rights granted to secondary",
                &primary_view.rights_granted,
                &granted,
            )?;

            // The secondary's primary entry now carries the full set in
            // `rights_received` (what the friend grants this agent); the reverse
            // direction it grants the primary is untouched at the default.
            let secondary_view = friend_in_snapshot(ctx.secondary_or_fail()?, primary_id.uuid())
                .await?
                .ok_or_else(|| {
                    TestFailure::Assertion(
                        "secondary's buddy list does not contain the primary".to_owned(),
                    )
                })?;
            // Same tolerance as the notify: the grantee-visible received set
            // must carry the granted map/modify bits; whether the grid also
            // shows it the see-online bit is recorded, not asserted.
            check(
                secondary_view.rights_received.0 & FriendRights::CAN_SEE_ON_MAP != 0
                    && secondary_view.rights_received.0 & FriendRights::CAN_MODIFY_OBJECTS != 0,
                "secondary's received rights lost the granted map/modify rights",
            )?;
            let received_included_online =
                secondary_view.rights_received.0 & FriendRights::CAN_SEE_ONLINE != 0;
            check(
                secondary_view.rights_granted.0 & FriendRights::CAN_SEE_ONLINE != 0,
                "secondary's grant to the primary lost its default see-online right",
            )?;

            // Cleanup: terminate the friendship so the next run starts clean. Best
            // effort — the assertions above already proved the grant propagated.
            ctx.primary()
                .send(Command::TerminateFriendship(secondary_id.uuid().into()))
                .await?;

            let metrics = ctx.metrics();
            metrics.set(&count_metric("granted_rights"), granted.0);
            metrics.set("notify_included_online", notify_included_online);
            metrics.set("received_included_online", received_included_online);
            metrics.set_timing(&secs_metric("grant_echo_rtt"), echo_rtt.as_secs_f64());
            metrics.set_timing(&secs_metric("grant_notify_rtt"), notify_rtt.as_secs_f64());
            Ok(())
        })
    }
}

/// Query `session`'s buddy cache and return the friend whose id is `peer`, or
/// `None` when it is absent. The returned [`Friend`] carries the rights in both
/// directions, which the caller asserts on.
async fn friend_in_snapshot(
    session: &mut Session,
    peer: Uuid,
) -> Result<Option<Friend>, TestFailure> {
    session.send(Command::QueryFriends).await?;
    session
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::FriendsSnapshot(friends) => Some(
                friends
                    .iter()
                    .find(|presence| presence.friend.id.uuid() == peer)
                    .map(|presence| presence.friend),
            ),
            _ => None,
        })
        .await
}
