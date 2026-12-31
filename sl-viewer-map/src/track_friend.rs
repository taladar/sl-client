//! Following a tracked friend across the grid.
//!
//! An avatar in view is followed by its own position. A friend further off is
//! followed by the grid's word, the reference's `LLAvatarTracker`
//! (`llcallingcard.cpp`): `TrackAgent` asks the simulator to point the coarse
//! locations at the friend while they are in the agent's region, and
//! `FindAgent`, repeated while nothing else says where they are, answers with
//! their place on the grid. Both grids answer only for a friend who is online
//! and grants the map right, and OpenSim never points the coarse locations
//! (`book/src/gridspec/friends.md`).
//!
//! What the grid says is kept in [`MapTracking`], which the two maps and the
//! in-world beacon draw from while the friend is not in view.

use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, Command, RegionHandle, SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
};

use crate::minimap::global_from_bevy;
use crate::social::{FoundAvatar, FriendsModel, MapTracking, TrackTarget};
use crate::world_api::AvatarState;

/// How long the grid's last word on a friend stands before it is asked again,
/// in seconds (`FIND_FREQUENCY`).
const FIND_SECONDS: f64 = 29.7;

/// How long the grid's last word on a friend is believed, in seconds
/// (`OFFLINE_SECONDS`).
const LOST_SECONDS: f64 = 37.7;

/// The height, in metres, a coarse location carries when it does not know it.
const COARSE_HEIGHT_UNKNOWN: u16 = 1020;

/// The global position (metres east, north, up) of what is tracked: the
/// location, the avatar in view, or where the grid said a friend is. `origin`
/// is the scene origin's global position.
pub(crate) fn tracked_position(
    tracking: &MapTracking,
    avatars: &AvatarState,
    transforms: &Query<&GlobalTransform>,
    origin: (f64, f64),
) -> Option<(f64, f64, f32)> {
    match tracking.target? {
        TrackTarget::Location { east, north, up } => Some((east, north, up)),
        TrackTarget::Avatar(agent) => avatars
            .root_entity_of(agent)
            .and_then(|entity| transforms.get(entity).ok())
            .map(|transform| global_from_bevy(origin, transform.translation()))
            .or_else(|| {
                let found = tracking.found(agent)?;
                Some((found.east, found.north, found.up))
            }),
    }
}

/// The friend being followed, and what was asked about them.
#[derive(Debug, Default)]
struct Followed {
    /// The friend.
    friend: Option<AgentKey>,
    /// The region whose simulator was told to track them.
    region: Option<RegionHandle>,
    /// When the grid was last asked where they are.
    asked: f64,
    /// When their position was last known.
    heard: f64,
}

/// Where `event` says an avatar is. `up` is the height last known, which a
/// `FindAgent` answer does not carry.
fn sighting(event: &SlSessionEvent, up: f32) -> Option<FoundAvatar> {
    match event {
        SlSessionEvent::FindAgentReply {
            prey, locations, ..
        } => {
            let (east, north) = *locations.last()?;
            Some(FoundAvatar {
                agent: AgentKey::from(*prey),
                east,
                north,
                up,
            })
        }
        SlSessionEvent::CoarseLocationUpdate {
            locations,
            prey: Some(index),
            region_handle,
            ..
        } => {
            let location = locations.get(*index)?;
            let (west, south) = region_handle.global_coordinates();
            Some(FoundAvatar {
                agent: location.agent_id,
                east: f64::from(west) + f64::from(location.x),
                north: f64::from(south) + f64::from(location.y),
                up: if location.z >= COARSE_HEIGHT_UNKNOWN {
                    0.0
                } else {
                    f32::from(location.z)
                },
            })
        }
        _other => None,
    }
}

/// Follow the tracked friend: take in what the grid says of them, ask it
/// again when that grows old, and stop when they go offline or no longer let
/// the agent see them on the map (`LLFloaterWorldMap::friendsChanged`).
fn follow_tracked_friend(
    mut events: MessageReader<SlEvent>,
    mut tracking: ResMut<MapTracking>,
    friends: Option<Res<FriendsModel>>,
    (identity, avatars): (Res<SlIdentity>, Res<AvatarState>),
    time: Res<Time>,
    mut followed: Local<Followed>,
    mut commands: MessageWriter<SlCommand>,
) {
    let now = time.elapsed_secs_f64();
    let mut ended = false;
    for event in events.read() {
        ended |= matches!(
            event.0,
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_)
        );
        let up = followed
            .friend
            .and_then(|friend| tracking.found(friend))
            .map_or(0.0, |found| found.up);
        if let Some(found) = sighting(&event.0, up)
            && followed.friend == Some(found.agent)
        {
            tracking.note_found(found);
            followed.heard = now;
        }
    }
    let mut target = match tracking.target {
        Some(TrackTarget::Avatar(agent)) => Some(agent),
        Some(TrackTarget::Location { .. }) | None => None,
    };
    if ended {
        // Nobody is left to ask, and the next session's avatar may know
        // nobody of this one's.
        if target.is_some() {
            tracking.stop();
        }
        *followed = Followed::default();
        return;
    }
    let mappable = |agent: &AgentKey| {
        friends
            .as_deref()
            .is_some_and(|friends| friends.is_mappable(*agent))
    };
    if let Some(friend) = followed.friend
        && target == Some(friend)
        && !mappable(&friend)
    {
        info!("map: the tracked friend can no longer be seen on the map");
        tracking.stop();
        target = None;
    }
    let wanted = target.filter(mappable);
    let Some(own) = identity.agent_id else {
        return;
    };
    if wanted != followed.friend || (wanted.is_some() && followed.region != identity.region_handle)
    {
        let prey_id = wanted.unwrap_or_else(|| AgentKey::from(Uuid::nil()));
        commands.write(SlCommand(Command::TrackAgent { prey_id }));
        if let Some(prey) = wanted {
            commands.write(SlCommand(Command::FindAgent { hunter: own, prey }));
        }
        *followed = Followed {
            friend: wanted,
            region: identity.region_handle,
            asked: now,
            heard: now,
        };
        return;
    }
    let Some(prey) = wanted else {
        return;
    };
    if avatars.root_entity_of(prey).is_some() {
        followed.heard = now;
        return;
    }
    if now - followed.heard.max(followed.asked) >= FIND_SECONDS {
        commands.write(SlCommand(Command::FindAgent { hunter: own, prey }));
        followed.asked = now;
    }
    if now - followed.heard >= LOST_SECONDS && tracking.found(prey).is_some() {
        tracking.forget_found();
    }
}

/// Follows the tracked friend for the maps and the beacon.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrackFriendPlugin;

impl Plugin for TrackFriendPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MapTracking>()
            .add_systems(Update, follow_tracked_friend);
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CoarseLocation, Command, Friend, FriendKey, FriendRights, RegionHandle,
        SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
    };

    use super::TrackFriendPlugin;
    use crate::social::{FriendsModel, MapTracking, TrackTarget};
    use crate::world_api::AvatarState;

    /// The own avatar.
    const OWN: u128 = 1;

    /// The friend.
    const FRIEND: u128 = 2;

    /// The avatar `number`.
    fn agent(number: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(number))
    }

    /// The questions asked so far: the friend tracked (nil for nobody), and
    /// the friend looked for.
    #[derive(Resource, Debug, Default)]
    struct Asked(Vec<(&'static str, AgentKey)>);

    /// Keep what is asked.
    fn keep(mut commands: MessageReader<SlCommand>, mut asked: ResMut<Asked>) {
        for command in commands.read() {
            match command.0 {
                Command::TrackAgent { prey_id } => asked.0.push(("track", prey_id)),
                Command::FindAgent { prey, .. } => asked.0.push(("find", prey)),
                _ => {}
            }
        }
    }

    /// An app in which the friend is online and grants the map right.
    fn app() -> App {
        let mut friends = FriendsModel::default();
        let friend = FriendKey::from(Uuid::from_u128(FRIEND));
        friends.note_friends(&[Friend {
            id: friend,
            rights_granted: FriendRights(0),
            rights_received: FriendRights(FriendRights::CAN_SEE_ON_MAP),
        }]);
        friends.set_online(&[friend], true);
        let identity = SlIdentity {
            agent_id: Some(agent(OWN)),
            region_handle: Some(RegionHandle::from_grid(1000, 1000)),
            ..SlIdentity::default()
        };
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<AvatarState>()
            .init_resource::<Asked>()
            .insert_resource(friends)
            .insert_resource(identity)
            .add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_plugins(TrackFriendPlugin)
            .add_systems(PostUpdate, keep);
        app
    }

    /// Track the avatar `number`.
    fn track(app: &mut App, number: u128) {
        app.world_mut().resource_mut::<MapTracking>().target =
            Some(TrackTarget::Avatar(agent(number)));
        app.update();
    }

    /// Let `seconds` pass.
    fn wait(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.update();
    }

    /// What was asked since the last call.
    fn asked(app: &mut App) -> Vec<(&'static str, AgentKey)> {
        core::mem::take(&mut app.world_mut().resource_mut::<Asked>().0)
    }

    /// Where the friend was found.
    fn found(app: &App) -> Option<(f64, f64, f32)> {
        app.world()
            .resource::<MapTracking>()
            .found(agent(FRIEND))
            .map(|found| (found.east, found.north, found.up))
    }

    /// The answer that `number` is at `(east, north)`.
    fn answer(number: u128, east: f64, north: f64) -> SlEvent {
        SlEvent(SlSessionEvent::FindAgentReply {
            hunter: Uuid::from_u128(OWN),
            prey: Uuid::from_u128(number),
            locations: vec![(east, north)],
        })
    }

    /// A tracked friend is asked about at once, again when nothing was heard
    /// for a while, and no more once tracking stops.
    #[test]
    fn a_tracked_friend_is_looked_for() {
        let mut app = app();
        track(&mut app, FRIEND);
        let friend = agent(FRIEND);
        assert_eq!(asked(&mut app), vec![("track", friend), ("find", friend)]);
        app.world_mut()
            .write_message(answer(FRIEND, 300_000.0, 310_000.0));
        app.world_mut().write_message(answer(3, 1.0, 1.0));
        app.update();
        assert_eq!(found(&app), Some((300_000.0, 310_000.0, 0.0)));
        wait(&mut app, 20.0);
        assert_eq!(asked(&mut app), vec![]);
        wait(&mut app, 10.0);
        assert_eq!(asked(&mut app), vec![("find", friend)]);
        assert_eq!(found(&app), Some((300_000.0, 310_000.0, 0.0)));
        wait(&mut app, 10.0);
        assert_eq!(found(&app), None, "an old answer is not believed");
        app.world_mut().resource_mut::<MapTracking>().stop();
        app.update();
        assert_eq!(
            asked(&mut app),
            vec![("track", AgentKey::from(Uuid::nil()))]
        );
    }

    /// The coarse locations place the friend the simulator points at.
    #[test]
    fn the_coarse_locations_move_the_friend() {
        let mut app = app();
        track(&mut app, FRIEND);
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::CoarseLocationUpdate {
                locations: vec![
                    CoarseLocation {
                        agent_id: agent(OWN),
                        x: 1,
                        y: 1,
                        z: 20,
                    },
                    CoarseLocation {
                        agent_id: agent(FRIEND),
                        x: 10,
                        y: 20,
                        z: 24,
                    },
                ],
                you: Some(0),
                prey: Some(1),
                region_handle: RegionHandle::from_grid(1000, 1000),
            }));
        app.update();
        assert_eq!(found(&app), Some((256_010.0, 256_020.0, 24.0)));
    }

    /// A new region's simulator is told of the friend again.
    #[test]
    fn a_new_region_is_told() {
        let mut app = app();
        track(&mut app, FRIEND);
        let _first = asked(&mut app);
        app.world_mut().resource_mut::<SlIdentity>().region_handle =
            Some(RegionHandle::from_grid(1002, 1000));
        app.update();
        let friend = agent(FRIEND);
        assert_eq!(asked(&mut app), vec![("track", friend), ("find", friend)]);
    }

    /// A friend who goes offline is tracked no longer.
    #[test]
    fn a_friend_who_leaves_is_let_go() {
        let mut app = app();
        track(&mut app, FRIEND);
        app.world_mut()
            .resource_mut::<FriendsModel>()
            .set_online(&[FriendKey::from(Uuid::from_u128(FRIEND))], false);
        app.update();
        assert_eq!(app.world().resource::<MapTracking>().target, None);
    }

    /// Nobody asks the grid about an avatar who is no friend; the avatar
    /// stays tracked, by what is in view.
    #[test]
    fn a_stranger_is_not_asked_about() {
        let mut app = app();
        track(&mut app, 3);
        assert_eq!(asked(&mut app), vec![]);
        assert_eq!(
            app.world().resource::<MapTracking>().target,
            Some(TrackTarget::Avatar(agent(3)))
        );
    }
}
