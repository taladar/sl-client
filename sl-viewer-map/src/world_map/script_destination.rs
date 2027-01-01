//! A place a script points the agent at (`llMapDestination`, `llMapBeacon`):
//! teleport boards, a vendor's way to its main store, a hunt's hints.
//!
//! The message, for all that it is called `ScriptTeleportRequest`, teleports
//! nobody. As in the reference's `process_script_teleport_request`, the place
//! is tracked like one clicked on the map, so that the map, the minimap and the
//! in-world beacon point to it, and the map opens there unless the script asked
//! for it to stay shut. Going there is left to the map's Teleport button.
//!
//! The script names the region, and only the grid knows where that is. A region
//! the map has heard of is tracked at once; for any other the map runs a search
//! by the name, in its own search field (`LLFloaterWorldMap::trackURL`), and
//! tracks the place once the grid answers. Where no region has the name, the
//! search's "None found." is what the user sees.

use bevy::prelude::*;
use sl_client_bevy::{
    Command, MapRegionInfo, RegionCoordinates, ScriptTeleportFlags, ScriptTeleportRequest,
    SlCommand, SlEvent, SlSessionEvent,
};

use super::track::height_field;
use super::{WORLD_MAP_FLOATER_ID, WorldMapModel, WorldMapState, search_key};
use crate::floater::{Floater, FloaterCommand, FloaterOp, floater_panel, show_floater};
use crate::minimap_math::REGION_WIDTH_METRES;
use crate::settings::ViewerSettings;
use crate::settings::keys::world_map::SETTING_SCRIPTS_SHOW;
use crate::social::{MapTracking, TrackTarget, TrackedPlace};
use crate::ui::UiPanelShown;

/// A place whose region the grid is being asked for.
#[derive(Debug, Clone, PartialEq)]
struct Awaited {
    /// The region's name as the script gave it.
    region: String,
    /// Where in the region.
    position: RegionCoordinates,
    /// What was tracked when the script asked. Once that changes, the user has
    /// turned to something else, and the place is forgotten.
    instead_of: Option<TrackTarget>,
}

/// The place a script pointed at last, while its region is not known. A newer
/// one replaces it.
#[derive(Resource, Debug, Default)]
pub(super) struct ScriptDestination(Option<Awaited>);

/// The map's window, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct MapWindow<'w, 's> {
    /// The windows, to find the map's.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
    /// Whether each is shown.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// Brings it to the front.
    raises: MessageWriter<'w, FloaterCommand>,
}

impl MapWindow<'_, '_> {
    /// Open the map, in front of the other windows if `focus` or if it was not
    /// open.
    fn show(&mut self, focus: bool) {
        show_floater(&self.floaters, &mut self.panels, WORLD_MAP_FLOATER_ID);
        if focus && let Some(floater) = floater_panel(&self.floaters, WORLD_MAP_FLOATER_ID) {
            self.raises.write(FloaterCommand {
                floater,
                op: FloaterOp::BringToFront,
            });
        }
    }
}

/// Track the places scripts point at, and open the map for them, unless
/// `ScriptsCanShowUI` is off.
pub(super) fn follow_script_destinations(
    (mut events, settings): (MessageReader<SlEvent>, Res<ViewerSettings>),
    model: Res<WorldMapModel>,
    mut state: ResMut<WorldMapState>,
    mut awaited: ResMut<ScriptDestination>,
    mut tracking: ResMut<MapTracking>,
    mut window: MapWindow,
    mut commands: MessageWriter<SlCommand>,
) {
    for event in events.read() {
        let SlSessionEvent::ScriptTeleport(request) = &event.0 else {
            continue;
        };
        if !settings
            .store()
            .get_bool(SETTING_SCRIPTS_SHOW)
            .unwrap_or(true)
        {
            continue;
        }
        info!(
            "the object {:?} points at {:?} in {:?}",
            request.object_name, request.position, request.region_name
        );
        if let Some(wanted) = wanted(request, tracking.target) {
            if region_named(&model, &wanted.region).is_none() {
                commands.write(SlCommand(Command::RequestMapByName {
                    name: wanted.region.clone(),
                }));
                state.search.take_over(&wanted.region);
            }
            awaited.0 = Some(wanted);
        }
        let asked = request.asked();
        if asked.contains(ScriptTeleportFlags::SHOW_MAP) {
            window.show(asked.contains(ScriptTeleportFlags::FOCUS_MAP));
        }
    }
    let Some(wanted) = awaited.0.take() else {
        return;
    };
    if tracking.target != wanted.instead_of {
        return;
    }
    if let Some(region) = region_named(&model, &wanted.region) {
        tracking.track_place(place_in(region, &wanted));
        // Select and show it also where it is the spot tracked already.
        state.followed = None;
        state.show_tracked = true;
    } else if state.search.ended.contains(&search_key(&wanted.region)) {
        info!("no region is called {:?}", wanted.region);
    } else {
        awaited.0 = Some(wanted);
    }
}

/// The place `request` is about, if it names a region.
fn wanted(request: &ScriptTeleportRequest, instead_of: Option<TrackTarget>) -> Option<Awaited> {
    Some(Awaited {
        region: request.region_name.as_ref()?.to_string(),
        position: request.position,
        instead_of,
    })
}

/// The region called `name`, in whichever case, if the map has heard of it.
fn region_named<'model>(model: &'model WorldMapModel, name: &str) -> Option<&'model MapRegionInfo> {
    let name = search_key(name);
    model.regions.values().find(|region| {
        region
            .name
            .as_ref()
            .is_some_and(|known| search_key(known.as_ref()) == name)
    })
}

/// Where `wanted` is, now that its region is known to be `region`. The metres
/// are whole, and may lie outside the region, as in the reference; the height
/// is one that the map's Z field can hold.
fn place_in(region: &MapRegionInfo, wanted: &Awaited) -> TrackedPlace {
    let axis = |grid: u32, local: f32| {
        let local = if local.is_finite() {
            local.trunc()
        } else {
            0.0
        };
        f64::from(grid).mul_add(f64::from(REGION_WIDTH_METRES), f64::from(local))
    };
    TrackedPlace {
        east: axis(region.grid_coordinates.x(), wanted.position.x()),
        north: axis(region.grid_coordinates.y(), wanted.position.y()),
        up: f32::from(height_field(wanted.position.z().trunc())),
        name: region
            .name
            .as_ref()
            .map_or_else(|| wanted.region.clone(), ToString::to_string),
        landmark: None,
    }
}

#[cfg(test)]
mod tests;
