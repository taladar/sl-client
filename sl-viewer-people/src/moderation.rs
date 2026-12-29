//! **Moderating an avatar** (`viewer-avatar-moderation-actions`): the one place
//! a Freeze, an Eject or an Estate entry turns into something on the wire.
//!
//! Every avatar menu writes a [`RequestModeration`], shown under the rights
//! [`AvatarModeration`] works out, and this module answers it as the
//! reference's `LLAvatarActions` does (`landFreezeMultiple`,
//! `landEjectMultiple`, `estateKickMultiple`, `estateTeleportHomeMultiple`,
//! `estateBanMultiple`):
//!
//! 1. **Drop whoever the agent has no right over**, so a mixed selection acts
//!    on the rest.
//! 2. **Ask**, once for the whole list, with the reference's dialog. It also
//!    settles what is still open: freeze or unfreeze, eject or eject and ban,
//!    this estate or all of them.
//! 3. **Send** one request per avatar to the simulator of the region it stands
//!    in *then*. An avatar that has left the known regions meanwhile is passed
//!    over. An estate ban goes to the agent's own region, and never names that
//!    estate's owner, whom no grid bans.
//!
//! What came of it is the simulator's to say, in its alerts.
//!
//! One dialog is up at a time and later requests wait for it, for the reason
//! [`crate::add_friend`] gives: an answer names its template, not its raise.

use std::collections::VecDeque;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, Command, EjectAction, EstateAccessScope, FreezeAction, SlCommand, SlIdentity,
};
use sl_viewer_map::moderation::AvatarModeration;

use crate::i18n::{TransArgs, Translator};
use crate::intents::{ModerationAction, RequestModeration};
use crate::notifications::{
    NotificationResponse, OkCancel, ShowNotification, TemplateRef, YesNoCancel,
};
use crate::world_api::AvatarState;
use crate::world_api::rlv_display::RlvDisplayFilter;

/// Freeze one avatar, or let it go.
const FREEZE: TemplateRef<YesNoCancel> = TemplateRef::new("FreezeAvatarFullname");
/// Freeze several, or let them go.
const FREEZE_MANY: TemplateRef<YesNoCancel> = TemplateRef::new("FreezeAvatarMultiple");
/// Eject one avatar, or ban it too.
const EJECT: TemplateRef<YesNoCancel> = TemplateRef::new("EjectAvatarFullname");
/// Eject several, or ban them too.
const EJECT_MANY: TemplateRef<YesNoCancel> = TemplateRef::new("EjectAvatarMultiple");
/// Eject one avatar, where the agent may not ban.
const EJECT_NO_BAN: TemplateRef<OkCancel> = TemplateRef::new("EjectAvatarFullnameNoBan");
/// Eject several, where the agent may not ban.
const EJECT_MANY_NO_BAN: TemplateRef<OkCancel> = TemplateRef::new("EjectAvatarMultipleNoBan");
/// Kick one avatar from the estate.
const KICK: TemplateRef<OkCancel> = TemplateRef::new("EstateKickUser");
/// Kick several from the estate.
const KICK_MANY: TemplateRef<OkCancel> = TemplateRef::new("EstateKickMultiple");
/// Send one avatar home.
const HOME: TemplateRef<OkCancel> = TemplateRef::new("EstateTeleportHomeUser");
/// Send several home.
const HOME_MANY: TemplateRef<OkCancel> = TemplateRef::new("EstateTeleportHomeMultiple");
/// Ban one avatar from this estate or from all.
const BAN: TemplateRef<YesNoCancel> = TemplateRef::new("EstateBanUser");
/// Ban several from this estate or from all.
const BAN_MANY: TemplateRef<YesNoCancel> = TemplateRef::new("EstateBanUserMultiple");

/// The path from a moderation request to the wire.
#[derive(Debug)]
pub struct ModerationPlugin;

impl Plugin for ModerationPlugin {
    /// Register the queue and the send / ask pair, the send first so that an
    /// answer frees the way for the next dialog in the same frame.
    fn build(&self, app: &mut App) {
        app.init_resource::<ModerationQueue>()
            .add_message::<RequestModeration>()
            .add_systems(
                Update,
                (send_confirmed_moderation, prompt_moderation_requests).chain(),
            );
    }
}

/// The dialog on screen, and the requests waiting for it to go.
#[derive(Resource, Debug, Default)]
struct ModerationQueue {
    /// What the dialog on screen asks, if one is.
    asking: Option<Question>,
    /// The requests that arrived meanwhile, in order.
    waiting: VecDeque<RequestModeration>,
}

/// One dialog's question.
#[derive(Debug)]
struct Question {
    /// The template it was asked with.
    template: &'static str,
    /// Whom it is about.
    targets: Vec<AgentKey>,
    /// What answering *all estates* to an estate ban reaches.
    all_estates: EstateAccessScope,
}

/// What an answered dialog settled on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// Freeze, or let go.
    Freeze(FreezeAction),
    /// Eject, or ban too.
    Eject(EjectAction),
    /// Kick from the estate.
    Kick,
    /// Send home.
    SendHome,
    /// Ban from the estate or estates.
    Ban(EstateAccessScope),
}

/// The world a moderation reads, bundled as one [`SystemParam`]: the rights,
/// where everyone is, and what they are called.
#[derive(Debug, SystemParam)]
struct ModerationWorld<'w, 's> {
    /// Whom the agent may moderate, and where they stand.
    rights: AvatarModeration<'w, 's>,
    /// The avatar mirror.
    avatars: Res<'w, AvatarState>,
    /// The RLV name restriction, which the dialogs keep to.
    display: RlvDisplayFilter<'w, 's>,
}

impl ModerationWorld<'_, '_> {
    /// The names of `agents`, a line each.
    fn names(&self, agents: &[AgentKey]) -> String {
        agents
            .iter()
            .map(|agent| self.display.avatar_label(&self.avatars, *agent))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// What *all estates* covers, in words, for an estate ban's dialog.
fn all_estates_text(
    world: &ModerationWorld,
    translator: &Translator,
    owner: Option<AgentKey>,
    reach: EstateAccessScope,
    own: Option<AgentKey>,
) -> String {
    let Some(owner_key) = owner else {
        return translator.get("moderation-all-estates");
    };
    if reach != EstateAccessScope::ManagedEstates && owner == own {
        return translator.get("moderation-all-estates-you-own");
    }
    let key = if reach == EstateAccessScope::ManagedEstates {
        "moderation-all-estates-you-manage"
    } else {
        "moderation-all-estates-owned-by"
    };
    let name = world.display.avatar_label(&world.avatars, owner_key);
    translator.format(key, &TransArgs::new().text("owner", &name))
}

/// Queue each request and, whenever no dialog is up, raise the next one's.
fn prompt_moderation_requests(
    mut requests: MessageReader<RequestModeration>,
    world: ModerationWorld,
    identity: Res<SlIdentity>,
    translator: Translator,
    mut queue: ResMut<ModerationQueue>,
    mut notifications: MessageWriter<ShowNotification>,
) {
    queue.waiting.extend(requests.read().cloned());
    while queue.asking.is_none() {
        let Some(RequestModeration { action, targets }) = queue.waiting.pop_front() else {
            return;
        };
        let targets = world.rights.permitted(action, &world.avatars, &targets);
        if targets.is_empty() {
            info!("moderation: no right to {action:?} anyone it was asked for");
            continue;
        }
        let many = targets.len() > 1;
        let pick = |one: &'static str, several: &'static str| if many { several } else { one };
        let (template, one_arg) = match action {
            ModerationAction::Freeze => (pick(FREEZE.name(), FREEZE_MANY.name()), "AVATAR_NAME"),
            ModerationAction::Eject => (
                if world.rights.may_ban_from_parcel(&world.avatars, &targets) {
                    pick(EJECT.name(), EJECT_MANY.name())
                } else {
                    pick(EJECT_NO_BAN.name(), EJECT_MANY_NO_BAN.name())
                },
                "AVATAR_NAME",
            ),
            ModerationAction::EstateKick => (pick(KICK.name(), KICK_MANY.name()), "EVIL_USER"),
            ModerationAction::EstateTeleportHome => {
                (pick(HOME.name(), HOME_MANY.name()), "AVATAR_NAME")
            }
            ModerationAction::EstateBan => (pick(BAN.name(), BAN_MANY.name()), "EVIL_USER"),
        };
        let arg = if many { "RESIDENTS" } else { one_arg };
        let mut dialog = ShowNotification::new(template).arg(arg, world.names(&targets));
        let mut all_estates = EstateAccessScope::ThisEstate;
        if action == ModerationAction::EstateBan
            && let Some((owner, reach)) = world.rights.ban_reach()
        {
            all_estates = reach;
            dialog = dialog.arg(
                "ALL_ESTATES",
                all_estates_text(&world, &translator, owner, reach, identity.agent_id),
            );
        }
        notifications.write(dialog);
        queue.asking = Some(Question {
            template,
            targets,
            all_estates,
        });
    }
}

/// What `response` tells the viewer to do, or `None` for a cancel or a
/// dismissal.
fn order_of(response: &NotificationResponse, all_estates: EstateAccessScope) -> Option<Order> {
    let of_three = |one: TemplateRef<YesNoCancel>, many: TemplateRef<YesNoCancel>| {
        response.answer(if response.is_for(one) { one } else { many })
    };
    let confirmed = |one: TemplateRef<OkCancel>, many: TemplateRef<OkCancel>| {
        response.answer(if response.is_for(one) { one } else { many }) == Some(OkCancel::Ok)
    };
    match of_three(FREEZE, FREEZE_MANY) {
        Some(YesNoCancel::Yes) => return Some(Order::Freeze(FreezeAction::Freeze)),
        Some(YesNoCancel::No) => return Some(Order::Freeze(FreezeAction::Unfreeze)),
        _other => {}
    }
    match of_three(EJECT, EJECT_MANY) {
        Some(YesNoCancel::Yes) => return Some(Order::Eject(EjectAction::Eject)),
        Some(YesNoCancel::No) => return Some(Order::Eject(EjectAction::EjectAndBan)),
        _other => {}
    }
    match of_three(BAN, BAN_MANY) {
        Some(YesNoCancel::Yes) => return Some(Order::Ban(EstateAccessScope::ThisEstate)),
        Some(YesNoCancel::No) => return Some(Order::Ban(all_estates)),
        _other => {}
    }
    if confirmed(EJECT_NO_BAN, EJECT_MANY_NO_BAN) {
        Some(Order::Eject(EjectAction::Eject))
    } else if confirmed(KICK, KICK_MANY) {
        Some(Order::Kick)
    } else if confirmed(HOME, HOME_MANY) {
        Some(Order::SendHome)
    } else {
        None
    }
}

/// Send what an answered dialog settled on. Any other answer sends nothing and
/// lets the next request ask.
fn send_confirmed_moderation(
    mut responses: MessageReader<NotificationResponse>,
    world: ModerationWorld,
    identity: Res<SlIdentity>,
    mut queue: ResMut<ModerationQueue>,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        let Some(question) = queue
            .asking
            .take_if(|question| question.template == response.template)
        else {
            continue;
        };
        let Some(order) = order_of(response, question.all_estates) else {
            continue;
        };
        if let Order::Ban(scope) = order {
            let owner = identity
                .region_handle
                .and_then(|region| world.rights.estate_owner(region));
            let targets: Vec<AgentKey> = question
                .targets
                .into_iter()
                .filter(|target| Some(*target) != owner)
                .collect();
            if !targets.is_empty() {
                commands.write(SlCommand(Command::BanFromEstate { targets, scope }));
            }
            continue;
        }
        for target in question.targets {
            let Some(region) = world.rights.region_of(&world.avatars, target) else {
                info!("moderation: {target} is in no region this viewer knows any more");
                continue;
            };
            // The agent's own region needs no naming: it is the root circuit.
            let region = (identity.region_handle != Some(region)).then_some(region);
            let command = match order {
                Order::Freeze(action) => Command::FreezeUser {
                    target,
                    action,
                    region,
                },
                Order::Eject(action) => Command::EjectUser {
                    target,
                    action,
                    region,
                },
                Order::SendHome => Command::TeleportHomeUser { target, region },
                Order::Kick | Order::Ban(_) => Command::KickEstateUser { target, region },
            };
            commands.write(SlCommand(command));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BAN, BAN_MANY, EJECT, EJECT_NO_BAN, FREEZE, FREEZE_MANY, HOME, KICK, KICK_MANY,
        ModerationPlugin,
    };
    use crate::intents::{ModerationAction, RequestModeration};
    use crate::notifications::{
        NotificationId, NotificationManager, NotificationResponse, OkCancel, ShowNotification,
        YesNoCancel,
    };
    use crate::social::{AgentGodLevel, GroupsModel};
    use crate::world_api::{AvatarEntities, AvatarState};
    use bevy::prelude::*;
    use core::net::{Ipv4Addr, SocketAddr};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, Command, GridCoordinates, Maturity, ProductType, RegionFlags, RegionHandle,
        RegionIdentity, RegionTerrainComposition, SlCommand, SlIdentity, SlParcelOverlay, SlRegion,
        SlRegionIdentity, Uuid, Vector,
    };
    use sl_viewer_kit::coords::sl_to_bevy_vec;

    /// The agent itself, who manages both regions.
    const OWN: u128 = 1;
    /// Two avatars in the agent's region.
    const HERE: [u128; 2] = [2, 3];
    /// An avatar in the region to the east.
    const EAST: u128 = 4;
    /// The owner of the estate, who stands in it.
    const OWNER: u128 = 5;

    /// A stable test agent.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// An id for a response the test writes: the path routes on the template.
    fn some_id() -> NotificationId {
        let mut manager = NotificationManager::default();
        manager.allocate_id()
    }

    /// The region to the east of the agent's.
    const fn east() -> RegionHandle {
        RegionHandle::from_grid(1001, 1000)
    }

    /// What the path produced over a whole test, in order.
    #[derive(Resource, Debug, Default)]
    struct Recorded {
        /// The dialogs raised.
        raised: Vec<ShowNotification>,
        /// The commands sent, in their debug form ([`Command`] compares no
        /// other way).
        sent: Vec<String>,
    }

    /// Fold the frame's raises and commands into [`Recorded`].
    fn record(
        mut shows: MessageReader<ShowNotification>,
        mut commands: MessageReader<SlCommand>,
        mut recorded: ResMut<Recorded>,
    ) {
        recorded.raised.extend(shows.read().cloned());
        for command in commands.read() {
            recorded.sent.push(format!("{:?}", command.0));
        }
    }

    /// An app with the moderation path, in two regions of an estate the agent
    /// manages for [`OWNER`].
    fn moderation_app() -> App {
        let home = RegionHandle::from_grid(1000, 1000);
        let mut app = App::new();
        app.add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<SlCommand>()
            .init_resource::<GroupsModel>()
            .init_resource::<AgentGodLevel>()
            .init_resource::<SlParcelOverlay>()
            .init_resource::<Recorded>()
            .insert_resource(SlIdentity {
                agent_id: Some(agent(OWN)),
                region_handle: Some(home),
                ..SlIdentity::default()
            })
            .add_plugins(ModerationPlugin)
            .add_systems(Last, record);
        crate::i18n::install_untranslated(&mut app);
        for handle in [home, east()] {
            app.world_mut().spawn((
                SlRegion {
                    handle,
                    sim: SocketAddr::from((Ipv4Addr::LOCALHOST, 9000)),
                },
                SlRegionIdentity(RegionIdentity {
                    sim_name: None,
                    region_id: Uuid::nil(),
                    region_handle: handle,
                    grid_coordinates: GridCoordinates::new(1000, 1000),
                    region_flags: RegionFlags::default(),
                    region_flags_extended: None,
                    region_protocols: 0,
                    maturity: Maturity::Pg,
                    product: ProductType::Unknown,
                    product_sku: String::new(),
                    product_name: String::new(),
                    colo_name: String::new(),
                    cpu_class_id: 0,
                    cpu_ratio: 0,
                    sim_owner: Uuid::from_u128(OWNER),
                    is_estate_manager: true,
                    water_height: 20.0,
                    billable_factor: 1.0,
                    terrain: RegionTerrainComposition {
                        detail_textures: [Uuid::nil(); 4],
                        start_heights: [0.0; 4],
                        height_ranges: [0.0; 4],
                    },
                }),
            ));
        }
        let mut avatars = AvatarState::default();
        avatars.origin = Some(home);
        let [first, second] = HERE;
        for (id, x) in [
            (OWN, 10.0),
            (first, 50.0),
            (second, 60.0),
            (OWNER, 70.0),
            (EAST, 300.0),
        ] {
            let at = sl_to_bevy_vec(&Vector {
                x,
                y: 50.0,
                z: 25.0,
            });
            let anchor = app
                .world_mut()
                .spawn(GlobalTransform::from_translation(at))
                .id();
            let _new = avatars.objects.insert(
                agent(id),
                AvatarEntities {
                    anchor,
                    label: anchor,
                },
            );
        }
        app.insert_resource(avatars);
        app
    }

    /// Ask for `action` on `ids`, and run a frame.
    fn request(app: &mut App, action: ModerationAction, ids: &[u128]) {
        app.world_mut().write_message(RequestModeration {
            action,
            targets: ids.iter().copied().map(agent).collect(),
        });
        app.update();
    }

    /// Answer the dialog of `template` with `button`, and run a frame.
    fn answer(app: &mut App, template: &'static str, button: &'static str) {
        app.world_mut().write_message(NotificationResponse {
            id: some_id(),
            template,
            button: Some(button.into()),
            ignored: false,
            input: None,
        });
        app.update();
    }

    /// The templates raised so far.
    fn raised(app: &App) -> Vec<&'static str> {
        app.world()
            .resource::<Recorded>()
            .raised
            .iter()
            .map(|show| show.template)
            .collect()
    }

    /// Whether exactly `expected` was sent, in order.
    fn assert_sent(app: &App, expected: &[Command]) {
        let expected: Vec<String> = expected
            .iter()
            .map(|command| format!("{command:?}"))
            .collect();
        assert_eq!(app.world().resource::<Recorded>().sent, expected);
    }

    /// Nothing is sent before the answer; then each avatar's request goes to
    /// the region it stands in.
    #[test]
    fn a_freeze_asks_once_and_reaches_each_region() {
        let mut app = moderation_app();
        let [first, _second] = HERE;
        request(&mut app, ModerationAction::Freeze, &[first, EAST]);
        assert_eq!(raised(&app), vec![FREEZE_MANY.name()]);
        assert_sent(&app, &[]);
        answer(&mut app, FREEZE_MANY.name(), YesNoCancel::No.name());
        assert_sent(
            &app,
            &[
                Command::FreezeUser {
                    target: agent(first),
                    action: sl_client_bevy::FreezeAction::Unfreeze,
                    region: None,
                },
                Command::FreezeUser {
                    target: agent(EAST),
                    action: sl_client_bevy::FreezeAction::Unfreeze,
                    region: Some(east()),
                },
            ],
        );
    }

    /// The parcel's ban is offered only to who may edit its ban list: not to
    /// a mere estate manager, but to a god.
    #[test]
    fn an_eject_offers_the_ban_only_with_the_right_to_it() {
        let mut app = moderation_app();
        let [first, _second] = HERE;
        request(&mut app, ModerationAction::Eject, &[first]);
        answer(&mut app, EJECT_NO_BAN.name(), OkCancel::Ok.name());
        app.insert_resource(AgentGodLevel(200));
        request(&mut app, ModerationAction::Eject, &[first]);
        answer(&mut app, EJECT.name(), YesNoCancel::No.name());
        assert_eq!(raised(&app), vec![EJECT_NO_BAN.name(), EJECT.name()]);
        let eject = |action| Command::EjectUser {
            target: agent(first),
            action,
            region: None,
        };
        assert_sent(
            &app,
            &[
                eject(sl_client_bevy::EjectAction::Eject),
                eject(sl_client_bevy::EjectAction::EjectAndBan),
            ],
        );
    }

    /// Requests wait their turn, and a cancelled one sends nothing.
    #[test]
    fn a_second_request_waits_for_the_first_answer() {
        let mut app = moderation_app();
        let [first, second] = HERE;
        request(&mut app, ModerationAction::EstateKick, &[first, second]);
        request(&mut app, ModerationAction::EstateTeleportHome, &[second]);
        assert_eq!(raised(&app), vec![KICK_MANY.name()]);
        answer(&mut app, KICK_MANY.name(), OkCancel::Cancel.name());
        assert_eq!(raised(&app), vec![KICK_MANY.name(), HOME.name()]);
        answer(&mut app, HOME.name(), OkCancel::Ok.name());
        assert_sent(
            &app,
            &[Command::TeleportHomeUser {
                target: agent(second),
                region: None,
            }],
        );
    }

    /// The estate ban is one command for everyone but the estate's owner, and
    /// *all estates* means those the agent manages.
    #[test]
    fn an_estate_ban_names_everyone_but_the_owner() {
        let mut app = moderation_app();
        let [first, second] = HERE;
        request(
            &mut app,
            ModerationAction::EstateBan,
            &[first, OWNER, second],
        );
        assert_eq!(raised(&app), vec![BAN_MANY.name()]);
        answer(&mut app, BAN_MANY.name(), YesNoCancel::No.name());
        request(&mut app, ModerationAction::EstateBan, &[first]);
        answer(&mut app, BAN.name(), YesNoCancel::Yes.name());
        assert_sent(
            &app,
            &[
                Command::BanFromEstate {
                    targets: vec![agent(first), agent(second)],
                    scope: sl_client_bevy::EstateAccessScope::ManagedEstates,
                },
                Command::BanFromEstate {
                    targets: vec![agent(first)],
                    scope: sl_client_bevy::EstateAccessScope::ThisEstate,
                },
            ],
        );
    }

    /// Whoever left before the answer is passed over, and a request with
    /// nobody the agent has a right over asks nothing.
    #[test]
    fn nobody_in_reach_means_nothing_sent() {
        let mut app = moderation_app();
        let [first, _second] = HERE;
        request(&mut app, ModerationAction::EstateKick, &[OWN, 77]);
        assert_eq!(raised(&app), Vec::<&str>::new());
        request(&mut app, ModerationAction::EstateKick, &[first]);
        let _gone = app
            .world_mut()
            .resource_mut::<AvatarState>()
            .objects
            .remove(&agent(first));
        answer(&mut app, KICK.name(), OkCancel::Ok.name());
        assert_sent(&app, &[]);
        // The answered dialog frees the way for the next.
        request(&mut app, ModerationAction::Freeze, &[EAST]);
        assert_eq!(raised(&app), vec![KICK.name(), FREEZE.name()]);
    }
}
