//! The gate's receive half over a real Bevy world: what a held restriction
//! leaves of each thing the grid sends.

use super::{
    ALLOWIDLE_AWAY_TIMEOUT_SECONDS, ATTACH, RlvImDecision, RlvIncomingChat, RlvPermissionAsk,
    RlvPermissionPlan, RlvSessionKind, TAKE_CONTROLS, TELEPORT, is_linden_name,
};
use crate::rlv::{RlvSession, rlv_string};
use crate::rlv_gate::{RlvGate, RlvNotice};
use bevy::ecs::system::{RunSystemError, RunSystemOnce as _};
use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{
    AgentKey, ChatAudible, ChatMessage, ChatSource, ChatType, ObjectKey, RegionCoordinates,
    SlIdentity, Uuid,
};
use sl_rlv::{RlvCommand, parse_chat_line};

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The collar every restriction here comes from.
const COLLAR: Uuid = Uuid::from_u128(0xc0);

/// The agent the viewer is logged in as.
const SELF: Uuid = Uuid::from_u128(0x5e1f);

/// Somebody nearby.
const STRANGER: Uuid = Uuid::from_u128(0x57);

/// Somebody the collar makes an exception for.
const OWNER: Uuid = Uuid::from_u128(0x0e);

/// A vendor the viewer has not seen rezzed.
const VENDOR: Uuid = Uuid::from_u128(0xfe);

/// A one-shot system's outcome as a test error.
fn ran<T>(result: Result<T, RunSystemError>) -> Result<T, TestError> {
    result.map_err(|error| format!("the system did not run: {error:?}").into())
}

/// A world logged in as [`SELF`] whose RLV session holds `line` from
/// [`COLLAR`] (none for an empty line).
fn world_holding(line: &str) -> Result<World, TestError> {
    let mut session = RlvSession::default();
    if !line.is_empty() {
        for command in parse_chat_line(line).ok_or("not an RLV line")? {
            let command: RlvCommand = command?;
            session.state_mut().apply(COLLAR, &command);
        }
    }
    let mut world = World::new();
    world.insert_resource(session);
    world.insert_resource(SlIdentity {
        agent_id: Some(AgentKey::from(SELF)),
        ..SlIdentity::default()
    });
    Ok(world)
}

/// A line of nearby chat from `source`.
fn said(source: ChatSource, chat_type: ChatType, text: &str) -> ChatMessage {
    ChatMessage {
        from_name: "Speaker".to_owned(),
        source,
        owner_id: None,
        chat_type,
        audible: ChatAudible::Fully,
        position: RegionCoordinates::new(128.0, 128.0, 25.0),
        message: text.to_owned(),
    }
}

/// What the gate makes of each of `lines`.
fn heard(world: &mut World, lines: Vec<ChatMessage>) -> Result<Vec<RlvIncomingChat>, TestError> {
    ran(world.run_system_once(move |gate: RlvGate| {
        lines
            .iter()
            .map(|line| gate.incoming_chat(line))
            .collect::<Vec<_>>()
    }))
}

/// With nothing held every line is shown as it came.
#[test]
fn nothing_held_shows_everything() -> Result<(), TestError> {
    let mut world = world_holding("")?;
    let shown = heard(
        &mut world,
        vec![said(
            ChatSource::Agent(AgentKey::from(STRANGER)),
            ChatType::Normal,
            "hello",
        )],
    )?;
    assert_eq!(shown, vec![RlvIncomingChat::Show]);
    Ok(())
}

/// `@recvchat` puts the ellipsis in place of another avatar's words and of an
/// unseen object's, leaves the agent's own words, an `llOwnerSay` and the
/// system alone, and lets an emote through; `@recvchat:<id>=add` excepts one
/// speaker.
#[test]
fn recvchat_censors_what_others_say() -> Result<(), TestError> {
    let mut world = world_holding(&format!("@recvchat=n,recvchat:{OWNER}=add"))?;
    let stranger = ChatSource::Agent(AgentKey::from(STRANGER));
    let vendor = ChatSource::Object(ObjectKey::from(VENDOR));
    let shown = heard(
        &mut world,
        vec![
            said(stranger, ChatType::Normal, "hello there"),
            said(vendor, ChatType::Normal, "buy me"),
            said(vendor, ChatType::Owner, "only you hear this"),
            said(
                ChatSource::Agent(AgentKey::from(SELF)),
                ChatType::Normal,
                "mine",
            ),
            said(
                ChatSource::Agent(AgentKey::from(OWNER)),
                ChatType::Normal,
                "kneel",
            ),
            said(ChatSource::System, ChatType::Normal, "region restart"),
            said(stranger, ChatType::Normal, "/me waves"),
        ],
    )?;
    let dots = || RlvIncomingChat::Replace("...".to_owned());
    assert_eq!(
        shown,
        vec![
            dots(),
            dots(),
            RlvIncomingChat::Show,
            RlvIncomingChat::Show,
            RlvIncomingChat::Show,
            RlvIncomingChat::Show,
            RlvIncomingChat::Show,
        ]
    );
    Ok(())
}

/// `@recvemote` replaces an emote with the emote ellipsis, and hides it
/// outright when the user turned the ellipsis off.
#[test]
fn recvemote_censors_emotes() -> Result<(), TestError> {
    let mut world = world_holding("@recvemote=n")?;
    let stranger = ChatSource::Agent(AgentKey::from(STRANGER));
    let shown = heard(
        &mut world,
        vec![
            said(stranger, ChatType::Normal, "/me waves"),
            said(stranger, ChatType::Normal, "hello"),
        ],
    )?;
    assert_eq!(
        shown,
        vec![
            RlvIncomingChat::Replace("/me ...".to_owned()),
            RlvIncomingChat::Show
        ]
    );
    Ok(())
}

/// `heard_chat` hands back the line itself, a copy carrying the replacement,
/// or nothing.
#[test]
fn heard_chat_carries_the_replacement() -> Result<(), TestError> {
    let mut world = world_holding("@recvchat=n")?;
    let line = said(
        ChatSource::Agent(AgentKey::from(STRANGER)),
        ChatType::Shout,
        "LOUD",
    );
    let heard = ran(world.run_system_once(move |gate: RlvGate| {
        gate.heard_chat(&line)
            .map(|heard| (heard.message.clone(), heard.chat_type))
    }))?;
    assert_eq!(heard, Some(("...".to_owned(), ChatType::Shout)));
    Ok(())
}

/// `@recvim` censors a live IM and tells its sender, but not an offline one
/// nor a Linden's; the strings are the user's.
#[test]
fn recvim_censors_live_ims() -> Result<(), TestError> {
    let mut world = world_holding("@recvim=n")?;
    let (live, offline, linden, local, remote) = ran(world.run_system_once(|gate: RlvGate| {
        let stranger = AgentKey::from(STRANGER);
        (
            gate.incoming_im(stranger, "Some Resident", false),
            gate.incoming_im(stranger, "Some Resident", true),
            gate.incoming_im(stranger, "Torley Linden", false),
            gate.blocked_recvim(),
            gate.blocked_recvim_remote(),
        )
    }))?;
    assert_eq!(live, RlvImDecision::Censor { tell_sender: true });
    assert_eq!(offline, RlvImDecision::Show);
    assert_eq!(linden, RlvImDecision::Show);
    assert_eq!(local, rlv_string(None, "blocked_recvim"));
    assert_eq!(remote, rlv_string(None, "blocked_recvim_remote"));
    Ok(())
}

/// A group invitation under `@recvim` is kept out unless the group is
/// excepted; a conference's is censored, and shown when its inviter is
/// excepted.
#[test]
fn recvim_judges_session_invitations() -> Result<(), TestError> {
    let group = Uuid::from_u128(0x6a);
    let mut world = world_holding(&format!("@recvim=n,recvim:{OWNER}=add"))?;
    let decisions = ran(world.run_system_once(move |gate: RlvGate| {
        let session = Uuid::from_u128(0xc0f);
        [
            gate.incoming_session_invite(group, AgentKey::from(OWNER), RlvSessionKind::Group),
            gate.incoming_session_invite(
                session,
                AgentKey::from(STRANGER),
                RlvSessionKind::Conference,
            ),
            gate.incoming_session_invite(
                session,
                AgentKey::from(OWNER),
                RlvSessionKind::Conference,
            ),
        ]
    }))?;
    assert_eq!(
        decisions,
        [
            RlvImDecision::Hide,
            RlvImDecision::Censor { tell_sender: false },
            RlvImDecision::Show,
        ]
    );
    let mut world = world_holding(&format!("@recvim=n,recvim:{group}=add"))?;
    let excepted = ran(world.run_system_once(move |gate: RlvGate| {
        gate.incoming_session_invite(group, AgentKey::from(STRANGER), RlvSessionKind::Group)
    }))?;
    assert_eq!(excepted, RlvImDecision::Show);
    Ok(())
}

/// `@accepttp` accepts an offer unasked, from anyone or from one named
/// avatar; `@tplure` refuses one; `@showloc` hides its words.
#[test]
fn teleport_offers_answer_to_their_behaviours() -> Result<(), TestError> {
    let stranger = AgentKey::from(STRANGER);
    let owner = AgentKey::from(OWNER);
    let mut world = world_holding(&format!("@accepttp:{OWNER}=add,accepttprequest=n"))?;
    let accepted = ran(world.run_system_once(move |gate: RlvGate| {
        (
            gate.auto_accepts_teleport_offer(owner),
            gate.auto_accepts_teleport_offer(stranger),
            gate.auto_accepts_teleport_request(stranger),
        )
    }))?;
    assert_eq!(accepted, (true, false, true));

    let mut world = world_holding("@tplure=n,tprequest=n,showloc=n")?;
    let refused = ran(world.run_system_once(move |gate: RlvGate| {
        (
            gate.allows_teleport_offer(stranger),
            gate.allows_teleport_request(stranger),
            gate.hides_teleport_message(stranger),
            gate.blocked_tplurerequest_remote(),
        )
    }))?;
    assert_eq!(
        refused,
        (
            false,
            false,
            true,
            rlv_string(None, "blocked_tplurerequest_remote")
        )
    );

    let mut world = world_holding("@fly=n")?;
    let open = ran(world.run_system_once(move |gate: RlvGate| {
        (
            gate.allows_teleport_offer(stranger),
            gate.hides_teleport_message(stranger),
        )
    }))?;
    assert_eq!(open, (true, false));
    Ok(())
}

/// `@tploc` refuses a script teleport permission and `@addattach` an attach
/// one; what is left is still asked, and a request with nothing left is
/// answered at once — unless it must be put to the user anyway.
#[test]
fn script_permissions_lose_what_rlv_refuses() -> Result<(), TestError> {
    let task = ObjectKey::from(VENDOR);
    let mut world = world_holding("@tploc=n,addattach=n")?;
    let (mixed, only_refused, must_ask) = ran(world.run_system_once(move |gate: RlvGate| {
        (
            gate.script_permissions(
                task,
                "Ball",
                TAKE_CONTROLS | TELEPORT,
                RlvPermissionAsk::Ordinary,
            ),
            gate.script_permissions(task, "Ball", ATTACH, RlvPermissionAsk::Ordinary),
            gate.script_permissions(task, "Ball", TELEPORT, RlvPermissionAsk::MustAsk),
        )
    }))?;
    assert_eq!(
        mixed,
        RlvPermissionPlan {
            grant: TAKE_CONTROLS,
            answered: false,
            refused: Some(RlvNotice::PermissionTeleport {
                object: "Ball".to_owned()
            }),
            notify: false,
        }
    );
    assert_eq!(
        only_refused,
        RlvPermissionPlan {
            grant: 0,
            answered: true,
            refused: Some(RlvNotice::PermissionAttach {
                object: "Ball".to_owned()
            }),
            notify: false,
        }
    );
    assert_eq!(
        must_ask,
        RlvPermissionPlan {
            grant: 0,
            answered: false,
            refused: Some(RlvNotice::PermissionTeleport {
                object: "Ball".to_owned()
            }),
            notify: false,
        }
    );
    Ok(())
}

/// `@acceptpermission` grants nothing to an object the viewer cannot see, as
/// the reference grants nothing without one; nothing held leaves a request as
/// it was.
#[test]
fn acceptpermission_needs_a_known_object() -> Result<(), TestError> {
    let task = ObjectKey::from(VENDOR);
    let mut world = world_holding("@acceptpermission=add")?;
    let unseen = ran(world.run_system_once(move |gate: RlvGate| {
        gate.script_permissions(task, "Ball", TAKE_CONTROLS, RlvPermissionAsk::Ordinary)
    }))?;
    assert_eq!(unseen, RlvPermissionPlan::unchanged(TAKE_CONTROLS));

    let mut world = world_holding("")?;
    let free = ran(world.run_system_once(move |gate: RlvGate| {
        gate.script_permissions(task, "Ball", ATTACH | TELEPORT, RlvPermissionAsk::Ordinary)
    }))?;
    assert_eq!(free, RlvPermissionPlan::unchanged(ATTACH | TELEPORT));
    Ok(())
}

/// `@allowidle` holds the away timeout at half an hour and keeps Away when
/// the away animation stops.
#[test]
fn allowidle_keeps_the_agent_away() -> Result<(), TestError> {
    let mut world = world_holding("@allowidle=n")?;
    let held = ran(world.run_system_once(|gate: RlvGate| {
        (
            gate.away_timeout_seconds(300),
            gate.clears_away_on_animation_stop(),
        )
    }))?;
    assert_eq!(held, (ALLOWIDLE_AWAY_TIMEOUT_SECONDS, false));

    let mut world = world_holding("")?;
    let free = ran(world.run_system_once(|gate: RlvGate| {
        (
            gate.away_timeout_seconds(300),
            gate.clears_away_on_animation_stop(),
        )
    }))?;
    assert_eq!(free, (300, true));
    Ok(())
}

/// A Linden is told by the last name, whatever its case.
#[test]
fn a_linden_is_told_by_the_last_name() {
    assert!(is_linden_name("Torley Linden"));
    assert!(is_linden_name("torley linden"));
    assert!(!is_linden_name("Linden Resident"));
    assert!(!is_linden_name("Someone Else"));
}
