//! The send-side gate over a real Bevy world: what a held restriction leaves
//! of each family the viewer's send paths ask, and which notice a refusal
//! raises.

use super::{ImRecipient, OpenImSessions, RlvBlocked, RlvGate, RlvNotice, RlvRefusals};
use crate::AvatarState;
use crate::rlv::{RlvSession, rlv_string};
use crate::rlv_inventory::RlvInventoryMirror;
use bevy::ecs::system::{RunSystemError, RunSystemOnce as _};
use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_client_bevy::{AgentKey, ChatChannel, ChatType, Command, SlIdentity, Uuid};
use sl_rlv::{RlvCommand, parse_chat_line};
use std::collections::HashSet;

/// A boxed error so a test can use `?` rather than `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The collar every restriction here comes from.
const COLLAR: Uuid = Uuid::from_u128(0xc0);

/// Someone to IM and give things to.
const FRIEND: Uuid = Uuid::from_u128(0xf1);

/// The notices raised so far, in order.
#[derive(Resource, Debug, Default)]
struct Seen(Vec<RlvNotice>);

/// A one-shot system's outcome as a test error, since [`RunSystemError`] is
/// not a [`core::error::Error`].
trait Ran<T> {
    /// The system's output, or why it did not run.
    fn ran(self) -> Result<T, TestError>;
}

impl<T> Ran<T> for Result<T, RunSystemError> {
    fn ran(self) -> Result<T, TestError> {
        self.map_err(|error| format!("the system did not run: {error:?}").into())
    }
}

/// A world whose RLV session holds `line` from [`COLLAR`] (none for an empty
/// line), with an observer recording every refusal notice.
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
    world.init_resource::<Seen>();
    world.add_observer(|blocked: On<RlvBlocked>, mut seen: ResMut<Seen>| {
        seen.0.push(blocked.0.clone());
    });
    Ok(world)
}

/// The commands as their debug text (a [`Command`] has no equality).
fn shown(commands: &[Command]) -> String {
    format!("{commands:?}")
}

/// A line of nearby chat, as the chat bar would send it, shown.
fn chat(message: &str, chat_type: ChatType, channel: i32) -> String {
    shown(&[Command::Chat {
        message: message.to_owned(),
        chat_type,
        channel: ChatChannel(channel),
    }])
}

/// With no RLV session at all, and with one holding nothing, every question
/// is yes and a line goes out exactly as typed.
#[test]
fn nothing_held_allows_everything() -> Result<(), TestError> {
    let mut bare = World::new();
    let (unrestricted, fly, sent) = bare
        .run_system_once(|gate: RlvGate| {
            (
                gate.is_unrestricted(),
                gate.allows(|rlv| rlv.can_fly()),
                gate.chat_commands(ChatChannel(0), ChatType::Shout, "hi"),
            )
        })
        .ran()?;
    assert!(unrestricted);
    assert!(fly);
    assert_eq!(shown(&sent), chat("hi", ChatType::Shout, 0));

    let mut empty = world_holding("")?;
    let unrestricted = empty
        .run_system_once(|gate: RlvGate| gate.is_unrestricted())
        .ran()?;
    assert!(unrestricted);
    Ok(())
}

/// A whole-outfit wear is refused while any point or layer is locked either
/// way, and allowed with nothing held or with only an unrelated restriction.
#[test]
fn an_outfit_replace_is_refused_by_any_point_or_layer_lock() -> Result<(), TestError> {
    let mut bare = World::new();
    assert!(
        bare.run_system_once(|gate: RlvGate| gate.allows_outfit_replace())
            .ran()?
    );
    for (line, allowed) in [
        ("@fly=n", true),
        ("@addattach:chest=n", false),
        ("@remattach=n", false),
        ("@addoutfit:shirt=n", false),
        ("@remoutfit=n", false),
    ] {
        let mut world = world_holding(line)?;
        let answer = world
            .run_system_once(|gate: RlvGate| gate.allows_outfit_replace())
            .ran()?;
        assert_eq!(answer, allowed, "{line}");
    }
    Ok(())
}

/// The attachments held on are the agent's own on a locked point, a temporary
/// one too, and none with nothing locked.
#[test]
fn a_point_lock_holds_on_what_is_worn_there() -> Result<(), TestError> {
    let own = AgentKey::from(Uuid::from_u128(0xa1));
    let other = AgentKey::from(Uuid::from_u128(0xa2));
    for (line, held) in [
        ("", vec![]),
        ("@fly=n", vec![]),
        ("@remattach:chest=n", vec![13_u128, 14]),
        ("@remattach=n", vec![13, 14, 15]),
    ] {
        let mut objects = crate::object_graph::tests::Fixture::new();
        let mut avatars = AvatarState::default();
        for (local, agent) in [(1, own), (2, other)] {
            let avatar = objects.track(local, local, None);
            avatars.by_scoped.insert(avatar, agent);
        }
        // Two on the chest, one of them from inventory, one on the skull, and
        // somebody else's on their chest.
        let from_inventory = objects.track(13, 1, Some(1));
        if let Some(mut tracked) = objects.state.tracked_mut(&from_inventory) {
            tracked.attachment_item = Some(Uuid::from_u128(0x17e));
        }
        let _temporary = objects.track(14, 1, Some(1));
        let _on_the_skull = objects.track(15, 1, Some(2));
        let _theirs = objects.track(16, 2, Some(1));

        let mut world = world_holding(line)?;
        world.insert_resource(objects.state);
        world.insert_resource(avatars);
        world.insert_resource(RlvInventoryMirror::default());
        world.insert_resource(SlIdentity {
            agent_id: Some(own),
            ..SlIdentity::default()
        });
        let answer = world
            .run_system_once(|gate: RlvGate| gate.attachments_held_on())
            .ran()?;
        let expected: HashSet<Uuid> = held.into_iter().map(Uuid::from_u128).collect();
        assert_eq!(answer, expected, "{line}");
    }
    Ok(())
}

/// A held restriction answers its own family and leaves the others alone.
#[test]
fn a_restriction_answers_its_family() -> Result<(), TestError> {
    let mut world = world_holding("@fly=n,temprun=n")?;
    let (fly, run, jump, typing) = world
        .run_system_once(|gate: RlvGate| {
            (
                gate.allows(|rlv| rlv.can_fly()),
                gate.allows(|rlv| rlv.can_temp_run()),
                gate.allows(|rlv| rlv.can_jump()),
                gate.allows(|rlv| rlv.can_send_typing_start()),
            )
        })
        .ran()?;
    assert!(!fly);
    assert!(!run);
    assert!(jump);
    assert!(typing);
    Ok(())
}

/// `@chatshout` and `@chatnormal` clamp the volume; a clamped public line
/// under `@sendchat` loses its text, as the façade's choke point decides.
#[test]
fn nearby_chat_goes_out_as_the_facade_decides() -> Result<(), TestError> {
    let mut world = world_holding("@chatshout=n")?;
    let sent = world
        .run_system_once(|gate: RlvGate| {
            gate.chat_commands(ChatChannel(0), ChatType::Shout, "hello there")
        })
        .ran()?;
    assert_eq!(shown(&sent), chat("hello there", ChatType::Normal, 0));

    let mut world = world_holding("@sendchat=n,chatnormal=n")?;
    let sent = world
        .run_system_once(|gate: RlvGate| {
            gate.chat_commands(ChatChannel(0), ChatType::Shout, "hello there")
        })
        .ran()?;
    assert_eq!(shown(&sent), chat("...", ChatType::Whisper, 0));
    Ok(())
}

/// `@redirchat` sends the line to its channel as a shout, the way every RLV
/// reply goes out, and nothing to nearby chat; it also stops the typing
/// announcement.
#[test]
fn redirected_chat_is_shouted_on_its_channel() -> Result<(), TestError> {
    let mut world = world_holding("@redirchat:2222=add")?;
    let (sent, typing) = world
        .run_system_once(|gate: RlvGate| {
            (
                gate.chat_commands(ChatChannel(0), ChatType::Normal, "hi"),
                gate.allows(|rlv| rlv.can_send_typing_start()),
            )
        })
        .ran()?;
    assert_eq!(shown(&sent), chat("hi", ChatType::Shout, 2222));
    assert!(!typing);
    Ok(())
}

/// `@sendim` replaces an IM's text rather than dropping it, and a conference
/// is filtered whenever it is held; nothing held sends the text as typed.
#[test]
fn a_blocked_im_carries_the_blocked_string() -> Result<(), TestError> {
    let blocked = rlv_string(None, "blocked_sendim");
    let mut world = world_holding("@sendim=n")?;
    let (agent, conference) = world
        .run_system_once(|gate: RlvGate| {
            (
                gate.outgoing_im_text(ImRecipient::Agent(FRIEND), "secret"),
                gate.outgoing_im_text(ImRecipient::Conference, "secret"),
            )
        })
        .ran()?;
    assert_eq!(agent, blocked);
    assert_eq!(conference, blocked);

    let mut world = world_holding("@fly=n")?;
    let agent = world
        .run_system_once(|gate: RlvGate| {
            gate.outgoing_im_text(ImRecipient::Agent(FRIEND), "secret")
        })
        .ran()?;
    assert_eq!(agent, "secret");
    Ok(())
}

/// `@startim` refuses a new conversation but not one already open, as the
/// reference's `hasOpenP2PSession` lets it go on.
#[test]
fn startim_spares_an_open_session() -> Result<(), TestError> {
    let mut world = world_holding("@startim=n")?;
    let closed = world
        .run_system_once(|gate: RlvGate| gate.allows_start_im(FRIEND))
        .ran()?;
    assert!(!closed);

    let mut open = OpenImSessions::default();
    assert!(open.replace(HashSet::from([FRIEND])));
    world.insert_resource(open);
    let reopened = world
        .run_system_once(|gate: RlvGate| gate.allows_start_im(FRIEND))
        .ran()?;
    assert!(reopened);
    Ok(())
}

/// A refused give raises the Share notice naming the recipient; an allowed
/// one raises nothing.
#[test]
fn a_refused_give_raises_the_share_notice() -> Result<(), TestError> {
    let mut world = world_holding("@share=n")?;
    let allowed = world
        .run_system_once(|mut refusals: RlvRefusals| refusals.check_give_to(AgentKey::from(FRIEND)))
        .ran()?;
    assert!(!allowed);
    assert_eq!(
        world.resource::<Seen>().0,
        vec![RlvNotice::Share {
            recipient: AgentKey::from(FRIEND)
        }]
    );

    let mut world = world_holding("@fly=n")?;
    let allowed = world
        .run_system_once(|mut refusals: RlvRefusals| refusals.check_give_to(AgentKey::from(FRIEND)))
        .ran()?;
    assert!(allowed);
    assert!(world.resource::<Seen>().0.is_empty());
    Ok(())
}

/// `@tplm` refuses a landmark teleport with the Teleport notice.
#[test]
fn a_refused_landmark_teleport_raises_the_teleport_notice() -> Result<(), TestError> {
    let mut world = world_holding("@tplm=n")?;
    let allowed = world
        .run_system_once(|gate: RlvGate, mut commands: Commands| {
            gate.check_landmark_teleport(&mut commands)
        })
        .ran()?;
    assert!(!allowed);
    assert_eq!(world.resource::<Seen>().0, vec![RlvNotice::Teleport]);
    Ok(())
}
