//! The World menu's entries about places: Teleport History, Places, Landmark
//! This Place, Set Home to Here and Teleport Home — what greys them and what
//! they do.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{
    Command, RegionCoordinates, RegionFlags, SlCommand, SlCurrentRegion, SlRegionFlags,
    StartLocationSlot, Vector,
};
use sl_viewer_social::AgentGodLevel;

use super::TOP_MENU_ELEMENT;
use crate::floater::{Floater, floater_panel, toggle_floater};
use crate::intents::{CreateLandmarkHere, OpenPlaces, PlacesPage};
use crate::places_floater::PLACES_FLOATER_ID;
use crate::ui::UiPanelShown;
use crate::ui_element::UiAction;
use crate::world_api::rlv::RlvDisplayRules;
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::{AgentRegionPosition, AvatarControls};

/// Holds while the Places window is open: the check mark on World ▸ Places.
pub(super) const PLACES_OPEN: &str = "places-open";
/// Holds while RLV lets the location be known, which a landmark tells.
pub(super) const CAN_LANDMARK_HERE: &str = "can-landmark-here";
/// Holds where the region lets a home be set, and for a god everywhere.
pub(super) const CAN_SET_HOME: &str = "can-set-home";
/// Holds while RLV lets the agent teleport home.
pub(super) const CAN_GO_HOME: &str = "can-go-home";

/// What the entries are greyed on, bundled as one [`SystemParam`].
#[derive(SystemParam)]
pub(super) struct TravelMenuFacts<'w, 's> {
    /// The windows.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
    /// Which of them are open.
    panels: Query<'w, 's, &'static UiPanelShown>,
    /// What RLV hides.
    rules: Option<Res<'w, RlvDisplayRules>>,
    /// The region the agent is in.
    region: Query<'w, 's, &'static SlRegionFlags, With<SlCurrentRegion>>,
    /// Whether the agent is a god.
    god: Option<Res<'w, AgentGodLevel>>,
}

impl TravelMenuFacts<'_, '_> {
    /// The conditions that hold, with `rlv` saying whether home is allowed.
    pub(super) fn conditions(&self, rlv: &RlvGate) -> Vec<&'static str> {
        let open = floater_panel(&self.floaters, PLACES_FLOATER_ID)
            .and_then(|panel| self.panels.get(panel).ok())
            .is_some_and(|shown| shown.0);
        let shown = self
            .rules
            .as_ref()
            .is_none_or(|rules| rules.can_show_location());
        let home = self.god.as_ref().is_some_and(|god| god.is_god())
            || self
                .region
                .iter()
                .any(|flags| flags.0.contains(RegionFlags::ALLOW_SET_HOME));
        [
            (PLACES_OPEN, open),
            (CAN_LANDMARK_HERE, shown),
            (CAN_SET_HOME, home),
            (CAN_GO_HOME, may_go_home(rlv)),
        ]
        .into_iter()
        .filter(|(_condition, holds)| *holds)
        .map(|(condition, _holds)| condition)
        .collect()
    }
}

/// Whether RLV lets the agent teleport home.
fn may_go_home(rlv: &RlvGate) -> bool {
    rlv.allows(|rlv| rlv.can_teleport_via_landmark(true))
}

/// What the entries write, bundled as one [`SystemParam`].
#[derive(SystemParam)]
pub(super) struct TravelMenuOut<'w> {
    /// The Places window, on a page.
    places: MessageWriter<'w, OpenPlaces>,
    /// A landmark of where the agent stands.
    landmark: MessageWriter<'w, CreateLandmarkHere>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
}

/// Carry out the entries.
pub(super) fn handle_travel_menu_actions(
    mut actions: MessageReader<UiAction>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
    position: Option<Res<AgentRegionPosition>>,
    controls: Option<Res<AvatarControls>>,
    rlv: RlvGate,
    mut out: TravelMenuOut,
) {
    for action in actions.read() {
        if action.element != TOP_MENU_ELEMENT {
            continue;
        }
        match action.action {
            "teleport-history" => {
                out.places.write(OpenPlaces {
                    page: PlacesPage::History,
                });
            }
            "toggle-places" => toggle_floater(&floaters, &mut panels, PLACES_FLOATER_ID),
            "landmark-here" => {
                out.landmark.write(CreateLandmarkHere::default());
            }
            "set-home" => {
                let Some(stands) = position.as_ref().and_then(|position| position.position())
                else {
                    warn!("set home: the avatar's position is not known yet");
                    continue;
                };
                let yaw = controls
                    .as_ref()
                    .and_then(|controls| controls.held_heading())
                    .unwrap_or_default();
                out.commands.write(SlCommand(set_home(stands, yaw)));
            }
            "teleport-home" if may_go_home(&rlv) => {
                out.commands
                    .write(SlCommand(Command::TeleportViaLandmark { landmark: None }));
            }
            _other => {}
        }
    }
}

/// The command that makes `stands` home, facing `yaw`.
fn set_home(stands: &Vector, yaw: f32) -> Command {
    Command::SetStartLocation {
        slot: StartLocationSlot::Home,
        position: RegionCoordinates::new(stands.x, stands.y, stands.z),
        look_at: Vector {
            x: yaw.cos(),
            y: yaw.sin(),
            z: 0.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::RegionHandle;

    /// An app with the handler, the agent standing at 10, 20, 30.
    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(AgentRegionPosition::at(
            RegionHandle::from_grid(1000, 1000),
            Vector {
                x: 10.0,
                y: 20.0,
                z: 30.0,
            },
        ))
        .add_message::<UiAction>()
        .add_message::<OpenPlaces>()
        .add_message::<CreateLandmarkHere>()
        .add_message::<SlCommand>()
        .add_systems(Update, handle_travel_menu_actions);
        app
    }

    /// What `action` sends to the grid.
    fn sent(app: &mut App, action: &'static str) -> Vec<Command> {
        app.world_mut().write_message(UiAction {
            element: TOP_MENU_ELEMENT,
            action,
        });
        app.update();
        app.world()
            .resource::<Messages<SlCommand>>()
            .iter_current_update_messages()
            .map(|command| command.0.clone())
            .collect()
    }

    /// Home is set where the avatar stands, and Teleport Home is the landmark
    /// teleport without a landmark.
    #[test]
    fn home_is_set_and_gone_to() {
        let mut app = app();
        assert!(matches!(
            sent(&mut app, "set-home").as_slice(),
            [Command::SetStartLocation { slot: StartLocationSlot::Home, position, look_at }]
                if *position == RegionCoordinates::new(10.0, 20.0, 30.0)
                    && look_at.x.to_bits() == 1.0_f32.to_bits()
        ));
        assert!(matches!(
            sent(&mut app, "teleport-home").as_slice(),
            [Command::TeleportViaLandmark { landmark: None }]
        ));
    }

    /// Home cannot be set before the avatar's position is known.
    #[test]
    fn no_home_without_a_position() {
        let mut app = app();
        app.world_mut().remove_resource::<AgentRegionPosition>();
        assert_eq!(sent(&mut app, "set-home").len(), 0);
    }

    /// Set Home to Here is offered where the region allows it, or to a god.
    #[test]
    fn home_is_offered_where_it_is_allowed() {
        let offered = |flags: RegionFlags, god: u8| {
            let mut app = App::new();
            app.insert_resource(AgentGodLevel(god));
            app.world_mut()
                .spawn((SlCurrentRegion, SlRegionFlags(flags)));
            app.world_mut()
                .run_system_cached(|facts: TravelMenuFacts, rlv: RlvGate| facts.conditions(&rlv))
                .is_ok_and(|held| held.contains(&CAN_SET_HOME))
        };
        assert!(offered(RegionFlags::ALLOW_SET_HOME, 0));
        assert!(!offered(RegionFlags::from_bits(0), 0));
        assert!(offered(RegionFlags::from_bits(0), 200));
    }
}
