//! **State probes**: what a test asserts on that is not one widget, read from
//! the models the viewer already keeps — never scraped from the widgets that
//! draw them, and never computed per frame.
//!
//! Each reader takes the world when asked. The models of this crate's own
//! dependencies are read directly; the ones that live in the viewer's heavy
//! crates come through [`ProbeSources`], which the viewer's assembly fills.
//! The streams — the [`EventLog`](crate::EventLog) and the diagnostics
//! ([`read_diagnostics`](crate::read_diagnostics)) — are read by cursor.

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use sl_automation_proto::{
    AgentReadout, AnimationsReadout, CameraView, ClockTime, ConversationReadout,
    EnvironmentReadout, InventoryEntry, InventoryFolderReadout, InventoryRoot, MaterialsReadout,
    MirrorsReadout, NotificationReadout, OfferedButton, ParcelMediaReadout, ParticlesReadout,
    QuiescenceReadout, RegionReadout, SelectedObject, SkyReadout, StatusReadout, WaterReadout,
    WindReadout, WorldMapReadout,
};
use sl_client_bevy::{
    FolderState, InventoryFolderKey, SlAgentParcel, SlCurrentRegion, SlIdentity, SlRegion,
    SlRegionIdentity, rotation_to_azimuth_altitude,
};
use sl_viewer_inventory::inventory::InventoryModel;
use sl_viewer_kit::coords::{bevy_to_sl_vec, region_offset_bevy};
use sl_viewer_kit::slt;
use sl_viewer_notifications::{NotificationManager, NotificationRecord, ToastButton, template};
use sl_viewer_ui_core::i18n::Translator;
use sl_viewer_world_api::rlv::RlvEnvironmentSlot;
use sl_viewer_world_api::{
    AgentRegionPosition, AvatarControls, AvatarMotion, AvatarState, CameraMode, ObjectState,
    SelectionSet, TerrainState, ViewerCamera,
};

use crate::probe_sources::ProbeSources;
use crate::render_settle::PipelineStatus;

/// Why a probe could not answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    /// The app keeps no such model: a partial app, or a viewer whose assembly
    /// registered no source for it.
    #[error("this viewer has no {probe} to read")]
    Unavailable {
        /// What was asked for.
        probe: &'static str,
    },
    /// An inventory path names a folder the viewer does not know.
    #[error("no inventory folder {segment:?} at {path:?} (segment {index})")]
    NoSuchFolder {
        /// The whole path asked for.
        path: Vec<String>,
        /// The index of the first segment that named nothing.
        index: usize,
        /// That segment.
        segment: String,
    },
}

/// Every open conversation and its transcript, Nearby first.
///
/// # Errors
///
/// [`ProbeError::Unavailable`] when the app keeps no conversation model.
pub fn read_conversations(world: &mut World) -> Result<Vec<ConversationReadout>, ProbeError> {
    let reader = ProbeSources::of(world)
        .conversations
        .ok_or(ProbeError::Unavailable {
            probe: "conversation model",
        })?;
    Ok(reader(world))
}

/// Every notification still in the viewer's history, oldest first: its text,
/// the buttons it offers, whether it is on screen now and how it was answered.
///
/// A live one reports the buttons its card shows — a script dialog's own, a
/// permission request's — and one no longer shown the buttons its catalogue
/// template names (labelled in the current locale), where it has one. The
/// history is bounded
/// ([`HISTORY_CAP`](sl_viewer_notifications::HISTORY_CAP)); an app without
/// the notification host keeps none and reads empty.
#[must_use]
pub fn read_notifications(world: &mut World) -> Vec<NotificationReadout> {
    let live = ProbeSources::of(world)
        .live_notifications
        .map_or_else(Vec::new, |reader| reader(world));
    let records: Vec<NotificationRecord> = world
        .get_resource::<NotificationManager>()
        .map_or_else(Vec::new, |manager| manager.history().cloned().collect());
    let mut translator = SystemState::<Translator<'_>>::new(world);
    let translator = translator.get(world).ok();
    let offered = |button: &ToastButton| OfferedButton {
        name: button.name.clone(),
        label: button.label.clone(),
        default: button.is_default,
    };
    records
        .into_iter()
        .map(|record| {
            let shown = live
                .iter()
                .find(|(id, _buttons)| *id == record.id)
                .map(|(_id, buttons)| buttons.iter().map(offered).collect::<Vec<_>>());
            let buttons = shown.clone().unwrap_or_else(|| {
                template(record.template).map_or_else(Vec::new, |entry| {
                    entry
                        .form
                        .iter()
                        .map(|button| OfferedButton {
                            name: button.name.to_owned(),
                            label: translator.as_ref().map_or_else(
                                || button.label_key.to_owned(),
                                |translator| translator.get(button.label_key),
                            ),
                            default: button.is_default,
                        })
                        .collect()
                })
            });
            NotificationReadout {
                id: record.id.get(),
                template: record.template.to_owned(),
                text: record.body,
                buttons,
                live: shown.is_some(),
                response: record.response.map(std::borrow::Cow::into_owned),
            }
        })
        .collect()
}

/// The current region's entity parts: its handle and, once the handshake
/// arrived, its identity.
fn current_region(world: &mut World) -> Option<RegionReadout> {
    let mut regions =
        world.query_filtered::<(&SlRegion, Option<&SlRegionIdentity>), With<SlCurrentRegion>>();
    let (region, identity) = regions.iter(world).next()?;
    Some(RegionReadout {
        name: identity
            .and_then(|identity| identity.0.sim_name.as_ref())
            .map(ToString::to_string),
        handle: region.handle.get(),
        id: identity.map(|identity| identity.0.region_id),
    })
}

/// What the status bar shows: the region, the parcel, the balance and the
/// time — read from the models it is drawn from.
#[must_use]
pub fn read_status(world: &mut World) -> StatusReadout {
    let now = slt::current_slt(slt::now_unix());
    StatusReadout {
        region: current_region(world).and_then(|region| region.name),
        parcel: world
            .get_resource::<SlAgentParcel>()
            .and_then(|parcel| parcel.current.as_ref())
            .map(|parcel| parcel.name.clone())
            .filter(|name| !name.is_empty()),
        balance: ProbeSources::of(world)
            .balance
            .and_then(|reader| reader(world)),
        time: ClockTime {
            hour: now.hour,
            minute: now.minute,
        },
    }
}

/// The own agent: who, where, on what, how far through a teleport, how the
/// camera is driven and which way the avatar faces.
#[must_use]
pub fn read_agent(world: &mut World) -> AgentReadout {
    let teleport = ProbeSources::of(world)
        .teleport
        .and_then(|reader| reader(world));
    AgentReadout {
        agent_id: world
            .get_resource::<SlIdentity>()
            .and_then(|identity| identity.agent_id)
            .map(|agent| agent.uuid()),
        region: current_region(world),
        position: world
            .get_resource::<AgentRegionPosition>()
            .and_then(AgentRegionPosition::position)
            .map(|at| [at.x, at.y, at.z]),
        seated_on: world
            .get_resource::<SlAgentParcel>()
            .and_then(|parcel| parcel.seated_on)
            .map(|seat| seat.uuid()),
        teleport,
        camera: world.get_resource::<CameraMode>().map(|mode| match mode {
            CameraMode::ThirdPerson => CameraView::ThirdPerson,
            CameraMode::Mouselook => CameraView::Mouselook,
            CameraMode::Flycam => CameraView::Flycam,
        }),
        heading: world
            .get_resource::<AvatarControls>()
            .and_then(AvatarControls::held_heading),
        camera_eye: camera_eye(world),
        ground_height: ground_height(world),
        foot_plane: foot_plane(world),
        feet: ProbeSources::of(world)
            .own_feet
            .and_then(|reader| reader(world)),
        published_bakes: ProbeSources::of(world)
            .published_bakes
            .map(|reader| reader(world))
            .unwrap_or_default(),
    }
}

/// The land height under the agent, as the avatar ground floor reads it
/// ([`TerrainState::land_height`]: the live patches, else the retained land
/// cache, which a relog fills from disk). `None` before the region or the
/// agent's position is known, or while no ground there is.
fn ground_height(world: &World) -> Option<f32> {
    let (region, at) = world
        .get_resource::<AgentRegionPosition>()
        .and_then(AgentRegionPosition::current)?;
    world
        .get_resource::<TerrainState>()?
        .land_height(region, at.x, at.y)
}

/// The collision (foot) plane the grid last reported under the own avatar,
/// as the avatar ground floor reads it ([`AvatarMotion::collision_plane`]).
/// `None` before the own avatar is drawn, or when its last update carried no
/// plane.
fn foot_plane(world: &World) -> Option<[f32; 4]> {
    let agent = world
        .get_resource::<SlIdentity>()
        .and_then(|identity| identity.agent_id)?;
    let anchor = world.get_resource::<AvatarState>()?.anchor_of(agent)?;
    world.get::<AvatarMotion>(anchor)?.collision_plane()
}

/// Where the viewer camera's eye is, region-local to the agent's region: its
/// drawn position less the region's offset from the scene origin, in Second
/// Life axes — as the world model places an object. `None` before the camera
/// exists or the region is known.
fn camera_eye(world: &mut World) -> Option<[f32; 3]> {
    let handle = world
        .get_resource::<SlIdentity>()
        .and_then(|identity| identity.region_handle)?;
    let origin = world
        .get_resource::<ObjectState>()
        .and_then(|objects| objects.origin);
    let mut cameras = world.query_filtered::<&GlobalTransform, With<ViewerCamera>>();
    let eye = cameras.iter(world).next()?.translation();
    let offset = region_offset_bevy(handle, origin);
    let local = bevy_to_sl_vec(Vec3::new(
        eye.x - offset.x,
        eye.y - offset.y,
        eye.z - offset.z,
    ));
    Some([local.x, local.y, local.z])
}

/// The environment being drawn: the sky the scene publishes for RLV's
/// `@getenv_*` — which is the one it renders — and whether the viewer's own
/// local sky stands in for the shared one, and — from the scene, through
/// [`ProbeSources::environment_scene`] — the water, a cross-fade under way, the
/// windows previewing and the local layer's tracks. An app without the environment scene has drawn no
/// sky and has no local one.
#[must_use]
pub fn read_environment(world: &mut World) -> EnvironmentReadout {
    let scene = ProbeSources::of(world)
        .environment_scene
        .map(|reader| reader(world))
        .unwrap_or_default();
    let slot = world.get_resource::<RlvEnvironmentSlot>();
    EnvironmentReadout {
        sky: slot.and_then(|slot| slot.rendered.as_ref()).map(|sky| {
            let (azimuth, elevation) = rotation_to_azimuth_altitude(&sky.sun_rotation);
            SkyReadout {
                name: sky.name.clone(),
                ambient: [sky.ambient.red(), sky.ambient.green(), sky.ambient.blue()],
                haze_density: sky.haze_density,
                sun: [azimuth, elevation],
            }
        }),
        local_sky: slot.is_some_and(|slot| slot.fixed_sky),
        transition: scene.transition,
        water: scene.water.map(|water| WaterReadout {
            name: water.name,
            fog_density: water.fog_density,
        }),
        previewing: scene.previewing,
        local: scene.local,
        clouds_paused: scene.clouds_paused,
    }
}

/// What the world map knows, through [`ProbeSources::world_map`]. An app
/// without a world map knows nothing.
#[must_use]
pub fn read_world_map(world: &mut World) -> WorldMapReadout {
    ProbeSources::of(world)
        .world_map
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The agent parcel's legacy media, through [`ProbeSources::parcel_media`]. An
/// app without the parcel media player has none.
#[must_use]
pub fn read_parcel_media(world: &mut World) -> ParcelMediaReadout {
    ProbeSources::of(world)
        .parcel_media
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The realtime mirrors captured live, through [`ProbeSources::mirrors`]. An
/// app that renders no mirrors captures none, and draws none.
#[must_use]
pub fn read_mirrors(world: &mut World) -> MirrorsReadout {
    ProbeSources::of(world)
        .mirrors
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The particle sources the scene simulates, each with what its cloud has
/// drawn since it was seeded, through [`ProbeSources::particles`]. An app
/// without the particle simulation simulates none.
#[must_use]
pub fn read_particles(world: &mut World) -> ParticlesReadout {
    ProbeSources::of(world)
        .particles
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The faces wearing a glTF render material, each with where its material
/// asset stands and what the face draws, through
/// [`ProbeSources::materials`]. An app without the material pipeline has
/// none.
#[must_use]
pub fn read_materials(world: &mut World) -> MaterialsReadout {
    ProbeSources::of(world)
        .materials
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The ambient wind noise, through [`ProbeSources::wind`]. An app without the
/// audio layer hears no wind.
#[must_use]
pub fn read_wind(world: &mut World) -> WindReadout {
    ProbeSources::of(world)
        .wind
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// What the avatars and animesh in view play, through
/// [`ProbeSources::animations`]. An app without the avatar layer plays
/// nothing.
#[must_use]
pub fn read_animations(world: &mut World) -> AnimationsReadout {
    ProbeSources::of(world)
        .animations
        .map(|reader| reader(world))
        .unwrap_or_default()
}

/// The edit selection in selection order, the primary last.
#[must_use]
pub fn read_selection(world: &World) -> Vec<SelectedObject> {
    let Some(selection) = world.get_resource::<SelectionSet>() else {
        return Vec::new();
    };
    let count = selection.len();
    selection
        .iter()
        .enumerate()
        .map(|(index, node)| SelectedObject {
            full_id: node.full.uuid(),
            local_id: node.scoped().id.0,
            primary: index.saturating_add(1) == count,
        })
        .collect()
}

/// The linkset roots the simulator asked to have highlighted, in the order
/// they were highlighted — none of them selected, so none primary. A root the
/// object model no longer knows the full id of is left out.
#[must_use]
pub fn read_highlights(world: &World) -> Vec<SelectedObject> {
    let (Some(selection), Some(objects)) = (
        world.get_resource::<SelectionSet>(),
        world.get_resource::<ObjectState>(),
    ) else {
        return Vec::new();
    };
    selection
        .highlighted()
        .iter()
        .filter_map(|(scoped, _entity)| {
            Some(SelectedObject {
                full_id: objects.full_key(scoped)?.uuid(),
                local_id: scoped.id.0,
                primary: false,
            })
        })
        .collect()
}

/// The inventory folder at `path` under `root` — each segment a sub-folder's
/// exact name, the first match where two share one — and what the viewer
/// knows of its contents. The empty path is the root itself.
///
/// # Errors
///
/// [`ProbeError::Unavailable`] when the app has no inventory model, and
/// [`ProbeError::NoSuchFolder`] naming the first segment the viewer knows no
/// folder for (the root itself, before the skeleton arrived).
pub fn read_inventory(
    world: &World,
    root: InventoryRoot,
    path: &[String],
) -> Result<InventoryFolderReadout, ProbeError> {
    let model = world
        .get_resource::<InventoryModel>()
        .ok_or(ProbeError::Unavailable {
            probe: "inventory model",
        })?;
    let missing = |index: usize, segment: &str| ProbeError::NoSuchFolder {
        path: path.to_vec(),
        index,
        segment: segment.to_owned(),
    };
    let root_folder = match root {
        InventoryRoot::Agent => model.agent_root(),
        InventoryRoot::Library => model.library_root(),
    }
    .ok_or_else(|| missing(0, ""))?;
    let mut folder = root_folder;
    for (index, segment) in path.iter().enumerate() {
        folder = model
            .child_folders_of(folder)
            .iter()
            .copied()
            .find(|child| {
                model
                    .folder_info(*child)
                    .is_some_and(|info| info.name == *segment)
            })
            .ok_or_else(|| missing(index, segment))?;
    }
    Ok(folder_readout(model, folder))
}

/// Every folder reachable from the `root` inventory's root folder, each with
/// its known contents, the root first and every folder before its own
/// sub-folders (a breadth-first walk). Empty when the model or the root is not
/// there yet.
#[must_use]
pub(crate) fn read_inventory_tree(
    world: &World,
    root: InventoryRoot,
) -> Vec<InventoryFolderReadout> {
    let Some(model) = world.get_resource::<InventoryModel>() else {
        return Vec::new();
    };
    let Some(root_folder) = (match root {
        InventoryRoot::Agent => model.agent_root(),
        InventoryRoot::Library => model.library_root(),
    }) else {
        return Vec::new();
    };
    let mut readouts = Vec::new();
    let mut queue = std::collections::VecDeque::from([root_folder]);
    let mut visited = std::collections::HashSet::new();
    while let Some(folder) = queue.pop_front() {
        if !visited.insert(folder) {
            continue;
        }
        queue.extend(model.child_folders_of(folder).iter().copied());
        readouts.push(folder_readout(model, folder));
    }
    readouts
}

/// One folder of `model` and its known contents.
fn folder_readout(model: &InventoryModel, folder: InventoryFolderKey) -> InventoryFolderReadout {
    let info = model.folder_info(folder);
    InventoryFolderReadout {
        id: folder.uuid(),
        name: info.map(|info| info.name.clone()).unwrap_or_default(),
        loaded: info.is_some_and(|info| matches!(info.state, FolderState::Loaded { .. })),
        folders: model
            .child_folders_of(folder)
            .iter()
            .filter_map(|child| model.folder_info(*child))
            .map(|child| InventoryEntry {
                id: child.folder_id.uuid(),
                name: child.name.clone(),
                kind: snake_case(&format!("{:?}", child.folder_type)),
            })
            .collect(),
        items: model
            .loaded_items_of(folder)
            .iter()
            .map(|item| InventoryEntry {
                id: item.item_id.uuid(),
                name: item.name.clone(),
                kind: snake_case(&format!("{:?}", item.asset_type)),
            })
            .collect(),
    }
}

/// A `Debug` spelling of a unit variant in snake case: `CurrentOutfit` is
/// `current_outfit`, `Unknown(7)` is `unknown(7)`.
fn snake_case(debug: &str) -> String {
    let mut out = String::with_capacity(debug.len().saturating_add(4));
    let mut previous_lower = false;
    for character in debug.chars() {
        if character.is_uppercase() {
            if previous_lower {
                out.push('_');
            }
            out.extend(character.to_lowercase());
            previous_lower = false;
        } else {
            out.push(character);
            previous_lower = character.is_lowercase() || character.is_ascii_digit();
        }
    }
    out
}

/// Whether the viewer has settled: the region is up, the own avatar has
/// arrived in it, nothing the scene asked for is outstanding, and no render
/// pipeline is compiling.
#[must_use]
pub fn read_quiescence(world: &mut World) -> QuiescenceReadout {
    let region_up = world
        .query_filtered::<(), With<SlCurrentRegion>>()
        .iter(world)
        .next()
        .is_some();
    let outstanding_by = ProbeSources::of(world)
        .scene_work
        .map(|reader| reader(world));
    QuiescenceReadout {
        region_up,
        agent_present: world
            .get_resource::<AgentRegionPosition>()
            .is_some_and(|position| position.position().is_some()),
        outstanding: outstanding_by
            .as_ref()
            .map(|buckets| buckets.values().copied().fold(0_u64, u64::saturating_add)),
        outstanding_by: outstanding_by.unwrap_or_default(),
        waiting_pipelines: world
            .get_resource::<PipelineStatus>()
            .map(PipelineStatus::waiting),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use bevy::prelude::{Entity, Vec3, World};
    use sl_automation_proto::SelectedObject;
    use sl_client_bevy::{
        AgentKey, CircuitId, ObjectExtraParams, ObjectKey, PrimLod, RegionLocalObjectId,
        ScopedObjectId, Uuid, pcode,
    };
    use sl_viewer_world_api::{
        INITIAL_TREE_TIER, ObjectState, SelectionSet, ShapeFingerprint, TrackedObject,
        fixture_object,
    };

    use super::{read_highlights, read_selection, snake_case};

    /// A free-standing prim keyed `key`.
    fn root_prim(key: u128) -> TrackedObject {
        TrackedObject {
            entity: Entity::PLACEHOLDER,
            full_key: ObjectKey::from(Uuid::from_u128(key)),
            geometry: Entity::PLACEHOLDER,
            shape: ShapeFingerprint::of(&fixture_object(pcode::PRIMITIVE)),
            parent: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId::new(0)),
            is_root: true,
            parented: true,
            attachment_point: None,
            attachment_item: None,
            owner_id: AgentKey::from(Uuid::nil()),
            update_flags: 0,
            click_action: 0,
            material: 0,
            extra: ObjectExtraParams::default(),
            texture_animation: None,
            particles: None,
            text: String::new(),
            text_color: [0; 4],
            face_entities: Vec::new(),
            prim_lod: PrimLod::Low,
            tree_tier: INITIAL_TREE_TIER,
            animated: false,
            texture_entry: Vec::new(),
            media_url: None,
            scale: Vec3::ONE,
            local_echo: false,
        }
    }

    /// The highlights probe lists what the simulator asked to have
    /// highlighted, by full id and none primary, leaves out a root the object
    /// model no longer knows, and is not the selection.
    #[test]
    fn the_highlights_are_read_apart_from_the_selection() {
        let mut world = World::new();
        assert_eq!(read_highlights(&world), Vec::new());
        let scoped =
            |local| ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId::new(local));
        let mut objects = ObjectState::default();
        let _replaced = objects.insert_tracked(scoped(7), root_prim(0x77));
        let mut selection = SelectionSet::default();
        selection.highlight(scoped(7), Entity::PLACEHOLDER);
        selection.highlight(scoped(8), Entity::PLACEHOLDER);
        world.insert_resource(objects);
        world.insert_resource(selection);
        assert_eq!(
            read_highlights(&world),
            vec![SelectedObject {
                full_id: Uuid::from_u128(0x77),
                local_id: 7,
                primary: false,
            }]
        );
        assert_eq!(read_selection(&world), Vec::new());
    }

    #[test]
    fn debug_spellings_become_snake_case() {
        assert_eq!(snake_case("CurrentOutfit"), "current_outfit");
        assert_eq!(snake_case("Notecard"), "notecard");
        assert_eq!(snake_case("LSLText"), "lsltext");
        assert_eq!(snake_case("Unknown(7)"), "unknown(7)");
    }
}
