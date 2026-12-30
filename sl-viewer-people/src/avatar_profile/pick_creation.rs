//! A pick of a place picked elsewhere — a landmark's *Create Pick*: the own
//! profile opens on its Picks tab, and the new pick is selected there, ready
//! to be edited.
//!
//! The grid does not say no to one pick too many, so the pick is only made
//! once the list of those there are has arrived and has room. Where it has
//! none, the tab shows the full list, with its own *New* greyed.

use bevy::prelude::*;
use sl_client_bevy::{
    AgentKey, Command, PickKey, PickUpdate, SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
};

use super::{MAX_PICKS, PROFILE_TABS_ELEMENT, ProfileDirty, ProfileState, ProfileTab};
use crate::floater::{Floater, host_floater};
use crate::intents::{CreatePick, OpenAvatarProfile};
use crate::ui_tab::TabStrip;

/// The pick being made.
#[derive(Resource, Debug, Default)]
pub(super) struct PickCreation {
    /// What was asked for, while the list of picks is awaited.
    asked: Option<CreatePick>,
    /// Whether the window still has to turn to its Picks tab.
    turn: bool,
    /// The pick made, until it is listed.
    made: Option<PickKey>,
}

/// Take a request in: open the own profile and ask which picks there are.
pub(super) fn request_pick(
    mut requests: MessageReader<CreatePick>,
    identity: Option<Res<SlIdentity>>,
    mut creation: ResMut<PickCreation>,
    mut opens: MessageWriter<OpenAvatarProfile>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some(request) = requests.read().last() else {
        return;
    };
    let Some(agent) = identity.and_then(|identity| identity.agent_id) else {
        return;
    };
    *creation = PickCreation {
        asked: Some(request.clone()),
        turn: true,
        made: None,
    };
    opens.write(OpenAvatarProfile { agent });
    commands.write(SlCommand(Command::RequestAvatarPicks(agent)));
}

/// Turn the own profile to its Picks tab.
pub(super) fn turn_to_picks(
    mut creation: ResMut<PickCreation>,
    identity: Option<Res<SlIdentity>>,
    windows: Query<&ProfileState>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut strips: Query<(Entity, &mut TabStrip)>,
) {
    if !creation.turn {
        return;
    }
    let own = identity.and_then(|identity| identity.agent_id);
    for (entity, mut strip) in &mut strips {
        let is_own = strip.element == PROFILE_TABS_ELEMENT
            && host_floater(entity, &parents, &floaters)
                .and_then(|window| windows.get(window).ok())
                .is_some_and(|state| Some(state.target) == own);
        if is_own {
            strip.active = ProfileTab::Picks.index();
            creation.turn = false;
        }
    }
}

/// Make the pick once the list says there is room for it, and select it once
/// the list has it.
pub(super) fn make_pick(
    mut events: MessageReader<SlEvent>,
    identity: Option<Res<SlIdentity>>,
    mut creation: ResMut<PickCreation>,
    mut windows: Query<(&mut ProfileState, &mut ProfileDirty)>,
    mut commands: MessageWriter<SlCommand>,
) {
    let own = identity.and_then(|identity| identity.agent_id);
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::AvatarPicks { target_id, picks } => {
                let Some(agent) = own.filter(|agent| agent.uuid() == *target_id) else {
                    continue;
                };
                if let Some(asked) = creation.asked.take() {
                    if picks.len() < MAX_PICKS {
                        creation.made = Some(send_pick(asked, agent, &mut commands));
                    }
                    continue;
                }
                let Some((index, pick_id)) = creation.made.and_then(|made| {
                    let index = picks.iter().position(|pick| pick.pick_id == made)?;
                    Some((index, made))
                }) else {
                    continue;
                };
                creation.made = None;
                for (mut state, mut dirty) in &mut windows {
                    if state.target == agent {
                        state.selected_pick = index;
                        dirty.mark(ProfileTab::Picks);
                    }
                }
                commands.write(SlCommand(Command::RequestPickInfo {
                    creator_id: agent,
                    pick_id,
                }));
            }
            SlSessionEvent::LoggedOut | SlSessionEvent::Disconnected(_) => {
                *creation = PickCreation::default();
            }
            _other => {}
        }
    }
}

/// Send the pick `asked` for, and ask for the list that then has it.
fn send_pick(
    asked: CreatePick,
    agent: AgentKey,
    commands: &mut MessageWriter<SlCommand>,
) -> PickKey {
    let pick_id = PickKey::from(Uuid::new_v4());
    commands.write(SlCommand(Command::UpdatePick(PickUpdate {
        pick_id,
        parcel_id: Some(asked.parcel_id),
        name: asked.name,
        description: asked.description,
        snapshot_id: asked.snapshot_id,
        pos_global: asked.position,
        ..PickUpdate::default()
    })));
    commands.write(SlCommand(Command::RequestAvatarPicks(agent)));
    pick_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AvatarPick, GlobalCoordinates, ParcelKey};

    /// The own avatar.
    fn own() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA9))
    }

    /// An app with the own profile open and the systems of this module.
    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(SlIdentity {
            agent_id: Some(own()),
            ..SlIdentity::default()
        })
        .init_resource::<PickCreation>()
        .add_message::<CreatePick>()
        .add_message::<OpenAvatarProfile>()
        .add_message::<SlCommand>()
        .add_message::<SlEvent>()
        .add_systems(Update, (request_pick, turn_to_picks, make_pick).chain());
        app.world_mut()
            .spawn((ProfileState::new(own()), ProfileDirty::default()));
        app.world_mut().write_message(CreatePick {
            name: "Pier".to_owned(),
            description: "By the sea".to_owned(),
            parcel_id: ParcelKey::from(Uuid::from_u128(0x9A)),
            snapshot_id: None,
            position: GlobalCoordinates::new(256_010.0, 256_020.0, 30.0),
        });
        app.update();
        app
    }

    /// The picks of `ids`.
    fn picks(ids: impl IntoIterator<Item = PickKey>) -> Vec<AvatarPick> {
        ids.into_iter()
            .map(|pick_id| AvatarPick {
                pick_id,
                name: "Pick".to_owned(),
            })
            .collect()
    }

    /// Answer with the list `picks`; the picks sent in that frame.
    fn answer(app: &mut App, picks: Vec<AvatarPick>) -> Vec<PickUpdate> {
        app.world_mut()
            .write_message(SlEvent(SlSessionEvent::AvatarPicks {
                target_id: own().uuid(),
                picks,
            }));
        app.update();
        app.world()
            .resource::<Messages<SlCommand>>()
            .iter_current_update_messages()
            .filter_map(|command| match &command.0 {
                Command::UpdatePick(update) => Some(update.clone()),
                _other => None,
            })
            .collect()
    }

    /// The pick is made of the place asked for once the list is there, and
    /// selected once it is listed.
    #[test]
    fn a_pick_is_made_and_selected() {
        let mut app = app();
        let other = PickKey::from(Uuid::from_u128(1));
        let made = answer(&mut app, picks([other]));
        let names: Vec<(&str, &str)> = made
            .iter()
            .map(|pick| (pick.name.as_str(), pick.description.as_str()))
            .collect();
        assert_eq!(names, vec![("Pier", "By the sea")]);
        let listed = picks(
            [other]
                .into_iter()
                .chain(made.iter().map(|pick| pick.pick_id)),
        );
        assert_eq!(answer(&mut app, listed).len(), 0);
        let selected: Vec<usize> = app
            .world_mut()
            .query::<&ProfileState>()
            .iter(app.world())
            .map(|state| state.selected_pick)
            .collect();
        assert_eq!(selected, vec![1]);
    }

    /// A full list takes no more.
    #[test]
    fn a_full_list_takes_no_pick() {
        let mut app = app();
        let full = picks(std::iter::repeat_with(|| PickKey::from(Uuid::new_v4())).take(MAX_PICKS));
        assert_eq!(answer(&mut app, full).len(), 0);
        assert_eq!(answer(&mut app, Vec::new()).len(), 0);
    }
}
