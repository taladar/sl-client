//! The viewer's **probe sources**: the readers
//! [`sl_viewer_automation::ProbeSources`] names for the models that live in
//! the viewer's heavy crates, registered by the assembly so a state probe can
//! read every model the whole viewer keeps.
//!
//! Registering them costs nothing: a reader runs only when a probe asks.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use sl_viewer_automation::{
    FileDialogAnswer, LocalLayerReadout, LocalTrackReadout, ProbeSources, SceneEnvironment,
    SceneWater,
};
use sl_viewer_platform::file_dialog::{
    FileDialogBackend, FileDialogSelection, answer_pending_dialog,
};
use sl_viewer_world_scene::environment::{EnvironmentState, LocalEnvironment};
use sl_viewer_world_view::quiescence::SceneQuiescence;

use crate::status_bar::AgentBalance;

/// Every probe source the whole viewer has.
pub(crate) fn probe_sources() -> ProbeSources {
    ProbeSources {
        conversations: Some(sl_viewer_people::conversations::conversation_readouts),
        live_notifications: Some(sl_viewer_notices::notification_host::live_notifications),
        teleport: Some(sl_viewer_places::teleport_progress::teleport_readout),
        balance: Some(balance),
        scene_work: Some(scene_work),
        file_dialog: Some(answer_file_dialog),
        environment_scene: Some(environment_scene),
        published_bakes: Some(published_bakes),
        world_map: Some(sl_viewer_map::world_map::world_map_readout),
        parcel_media: Some(parcel_media),
        own_feet: Some(own_feet),
        mirrors: Some(mirrors),
        particles: Some(particles),
        materials: Some(materials),
        wind: Some(wind),
        animations: Some(animations),
    }
}

/// What each avatar in view with a rendered body and each animesh with a
/// control avatar plays, each in id order and its animations most recently
/// activated first.
fn animations(world: &mut World) -> sl_viewer_automation::AnimationsReadout {
    use sl_viewer_automation::{AnimatedReadout, PlayingAnimationReadout};
    use sl_viewer_world_avatar::animations::{
        AnimationManager, AnimationPlayback, PlayingAnimation,
    };
    use sl_viewer_world_avatar::animesh::ControlAvatarState;

    let readout = |playing: Vec<PlayingAnimation>| -> Vec<PlayingAnimationReadout> {
        playing
            .into_iter()
            .map(|animation| PlayingAnimationReadout {
                id: animation.id,
                sequence: animation.sequence,
                time: animation.time,
                duration: animation.duration,
                looping: animation.loops,
                stopping: animation.stopping,
            })
            .collect()
    };
    let now = world.get_resource::<Time>().map_or(0.0, Time::elapsed_secs);
    let (Some(manager), Some(playback)) = (
        world.get_resource::<AnimationManager>(),
        world.get_resource::<AnimationPlayback>(),
    ) else {
        return sl_viewer_automation::AnimationsReadout::default();
    };
    let mut agents: Vec<sl_client_bevy::AgentKey> = world
        .get_resource::<sl_viewer_world_api::AvatarState>()
        .map(|avatars| avatars.objects.keys().copied().collect())
        .unwrap_or_default();
    agents.sort_unstable();
    let avatars = agents
        .into_iter()
        .map(|agent| AnimatedReadout {
            id: agent.uuid(),
            animations: readout(playback.playing_animations(agent, now, manager)),
        })
        .collect();
    let animesh = world
        .get_resource::<ControlAvatarState>()
        .map(|control| {
            let mut objects: Vec<sl_client_bevy::ObjectKey> = control.animated_objects().collect();
            objects.sort_unstable();
            objects
                .into_iter()
                .map(|object| AnimatedReadout {
                    id: object.uuid(),
                    animations: readout(control.playing_animations(object, now, manager)),
                })
                .collect()
        })
        .unwrap_or_default();
    sl_viewer_automation::AnimationsReadout { avatars, animesh }
}

/// The ambient wind as the audio layer last worked it out, and whether a mixer
/// plays it.
fn wind(world: &mut World) -> sl_viewer_automation::WindReadout {
    use crate::ambient_wind::AmbientWind;

    let Some(wind) = world.get_resource::<AmbientWind>() else {
        return sl_viewer_automation::WindReadout::default();
    };
    sl_viewer_automation::WindReadout {
        heard: wind.heard,
        fade: wind.fade,
        region_wind: wind.region_wind.map(|(east, north)| [east, north]),
        apparent: wind.apparent,
        gain: wind.targets.gain,
        frequency: wind.targets.frequency,
        pan_right: wind.targets.pan_right,
        playing: wind.playing,
    }
}

/// The faces wearing a glTF render material, each by its object's full id
/// with where its material asset stands and what the face's material draws,
/// sorted by object and face.
fn materials(world: &mut World) -> sl_viewer_automation::MaterialsReadout {
    use sl_viewer_automation::{DrawnMaterial, MaterialFaceReadout, MaterialLoad, PbrFactors};
    use sl_viewer_world_objects::materials::{MaterialManager, MaterialStatus};

    let (Some(manager), Some(objects), Some(assets)) = (
        world.get_resource::<MaterialManager>(),
        world.get_resource::<sl_viewer_world_api::ObjectState>(),
        world.get_resource::<Assets<sl_viewer_kit::face_material::FaceMaterial>>(),
    ) else {
        return sl_viewer_automation::MaterialsReadout::default();
    };
    let mut faces: Vec<MaterialFaceReadout> = manager
        .pbr_faces()
        .filter_map(|view| {
            let full = objects.full_key(&view.scoped)?;
            let drawn = assets.get(&view.handle).map(|material| {
                let [red, green, blue, alpha] = material.base.base_color.to_linear().to_f32_array();
                DrawnMaterial {
                    pbr: material.extension.params.mode
                        == sl_viewer_kit::face_material::SL_FACE_MODE_PBR,
                    factors: PbrFactors {
                        base_color: [red, green, blue, alpha],
                        metallic: material.base.metallic,
                        roughness: material.base.perceptual_roughness,
                    },
                }
            });
            Some(MaterialFaceReadout {
                full_id: full.uuid(),
                face: view.face,
                material: view.material.uuid(),
                load: match view.status {
                    MaterialStatus::Decoded => MaterialLoad::Loaded,
                    MaterialStatus::Loading => MaterialLoad::Loading,
                    MaterialStatus::Unavailable => MaterialLoad::Unavailable,
                    MaterialStatus::Unrequested => MaterialLoad::Unrequested,
                },
                overridden: view.overridden,
                hidden: view.hidden,
                decoded: view.decoded.map(|decoded| PbrFactors {
                    base_color: decoded.base_color,
                    metallic: decoded.metallic_factor,
                    roughness: decoded.roughness_factor,
                }),
                drawn,
            })
        })
        .collect();
    faces.sort_by_key(|face| (face.full_id, face.face));
    sl_viewer_automation::MaterialsReadout { faces }
}

/// The particle sources the scene simulates, each by its object's full id
/// with what its cloud has drawn since it was seeded.
fn particles(world: &mut World) -> sl_viewer_automation::ParticlesReadout {
    let live = sl_viewer_world_scene::particles::live_clouds(world);
    let objects = world.get_resource::<sl_viewer_world_api::ObjectState>();
    let clouds = live
        .into_iter()
        .filter_map(|cloud| {
            let scoped = world
                .get::<sl_viewer_world_api::SceneObject>(cloud.source)?
                .scoped_id;
            let full = objects?.full_key(&scoped)?;
            Some(sl_viewer_automation::ParticleCloudReadout {
                full_id: full.uuid(),
                cloud: cloud.render.to_bits(),
                live: cloud.live,
                shown: cloud.shown,
                shown_frames: cloud.history.shown_frames,
                emptied: cloud.history.emptied,
                restarts: cloud.history.restarts,
            })
        })
        .collect();
    sl_viewer_automation::ParticlesReadout { clouds }
}

/// The realtime mirrors the hero probes capture, each by its prim's full id.
fn mirrors(world: &mut World) -> sl_viewer_automation::MirrorsReadout {
    let Some(live) = sl_viewer_world_scene::probes::live_mirrors(world) else {
        return sl_viewer_automation::MirrorsReadout::default();
    };
    let objects = world.get_resource::<sl_viewer_world_api::ObjectState>();
    let mirrors = live
        .bound
        .into_iter()
        .filter_map(|(entity, captures)| {
            let scoped = world
                .get::<sl_viewer_world_api::SceneObject>(entity)?
                .scoped_id;
            let full = objects?.full_key(&scoped)?;
            Some(sl_viewer_automation::MirrorReadout {
                full_id: full.uuid(),
                captures,
            })
        })
        .collect();
    sl_viewer_automation::MirrorsReadout {
        enabled: live.enabled,
        mirrors,
    }
}

/// The own avatar's feet as the pose pass last left them, region-local in
/// Second Life axes: each posed ankle and the height of the ground under it.
fn own_feet(world: &mut World) -> Option<sl_viewer_automation::FeetReadout> {
    use sl_viewer_kit::coords::{bevy_to_sl_vec, region_offset_bevy};

    let feet = world
        .get_resource::<sl_viewer_world_avatar::ground::AvatarGround>()?
        .own_feet()?;
    let origin = world
        .get_resource::<sl_viewer_world_api::TerrainState>()
        .and_then(sl_viewer_world_api::TerrainState::origin);
    let offset = region_offset_bevy(feet.region, origin);
    let foot = |foot: sl_viewer_world_avatar::ground::PlantedFoot| {
        // Component-wise plain `f32`, per the workspace convention: the
        // `arithmetic_side_effects` lint fires on `glam`'s operators.
        let ankle = bevy_to_sl_vec(bevy::math::Vec3::new(
            foot.ankle.x - offset.x,
            foot.ankle.y - offset.y,
            foot.ankle.z - offset.z,
        ));
        sl_viewer_automation::FootReadout {
            ankle: [ankle.x, ankle.y, ankle.z],
            ground: foot.ground.map(|ground| ground.y - offset.y),
        }
    };
    Some(sl_viewer_automation::FeetReadout {
        left: foot(feet.left),
        right: foot(feet.right),
        foot_ik_weight: feet.foot_ik_weight,
        standing: feet.standing,
    })
}

/// The agent parcel's legacy media as the parcel media player holds it, and how
/// many faces wear it.
fn parcel_media(world: &mut World) -> sl_viewer_automation::ParcelMediaReadout {
    use sl_viewer_media::media_engine::MediaEngineKind;
    use sl_viewer_world_view::parcel_media::{ParcelMediaFace, ParcelMediaPlayer};

    let faces = world
        .query_filtered::<(), With<ParcelMediaFace>>()
        .iter(world)
        .count();
    let Some(player) = world.get_resource::<ParcelMediaPlayer>() else {
        return sl_viewer_automation::ParcelMediaReadout::default();
    };
    let media = player.media();
    sl_viewer_automation::ParcelMediaReadout {
        url: media
            .and_then(|media| media.url.as_ref())
            .map(ToString::to_string),
        media_type: media.map(|media| media.mime.clone()).unwrap_or_default(),
        texture: media
            .and_then(|media| media.texture)
            .map(|texture| texture.uuid()),
        engine: player.live().map(|live| {
            match live.kind {
                MediaEngineKind::Web => "web",
                MediaEngineKind::Video => "video",
            }
            .to_owned()
        }),
        faces,
    }
}

/// Forward each UI sound the viewer raises to the automation event log's sound
/// stream, by the sound's name.
pub(crate) fn log_ui_sounds(
    mut raised: MessageReader<sl_viewer_ui_sounds::ui_sounds::PlayUiSound>,
    mut logged: MessageWriter<sl_viewer_automation::SoundRaised>,
) {
    for sound in raised.read() {
        logged.write(sl_viewer_automation::SoundRaised(sound.0.key()));
    }
}

/// Forward each collision sound the viewer queues to the automation event
/// log's sound stream, as `collision_sound`.
pub(crate) fn log_collision_sounds(
    mut queued: MessageReader<crate::world_sounds::CollisionSoundQueued>,
    mut logged: MessageWriter<sl_viewer_automation::SoundRaised>,
) {
    for _sound in queued.read() {
        logged.write(sl_viewer_automation::SoundRaised("collision_sound"));
    }
}

/// The scene's environment beyond the sky the RLV slot publishes: the water
/// drawn, a cross-fade under way, the windows previewing.
fn environment_scene(world: &mut World) -> SceneEnvironment {
    let Some(state) = world.get_resource::<EnvironmentState>() else {
        return SceneEnvironment::default();
    };
    SceneEnvironment {
        transition: state.transition_fraction(),
        water: state
            .water_at(sl_viewer_world_scene::sky::day_position(state))
            .map(|water| SceneWater {
                name: water.name,
                fog_density: water.water_fog_density,
            }),
        previewing: state
            .previewers()
            .map(|previewer| previewer.0.to_owned())
            .collect(),
        local: local_layer(state.local()),
        clouds_paused: state.cloud_scroll_paused(),
    }
}

/// The local environment layer's tracks, each by its settings' own name and
/// the asset it was loaded from.
fn local_layer(local: &LocalEnvironment) -> LocalLayerReadout {
    LocalLayerReadout {
        day: local.day().map(|track| LocalTrackReadout {
            name: track.settings.name.clone(),
            asset: track.asset,
        }),
        sky: local.sky().map(|track| LocalTrackReadout {
            name: track.settings.name.clone(),
            asset: track.asset,
        }),
        water: local.water().map(|track| LocalTrackReadout {
            name: track.settings.name.clone(),
            asset: track.asset,
        }),
    }
}

/// Answer the file dialog the viewer waits on with `picked`, or Cancel — when
/// the viewer waits on an answer at all rather than showing the desktop's
/// chooser.
fn answer_file_dialog(world: &mut World, picked: Option<PathBuf>) -> FileDialogAnswer {
    if world.get_resource::<FileDialogBackend>() != Some(&FileDialogBackend::Answered) {
        return FileDialogAnswer::ShownOnDesktop;
    }
    answer_pending_dialog(world, picked).map_or(FileDialogAnswer::NothingWaiting, |answered| {
        FileDialogAnswer::Answered {
            purpose: answered.purpose.into(),
            title: answered.title,
            folder: answered.selection == FileDialogSelection::Folder,
        }
    })
}

/// The baked textures the own avatar's client-side bake published.
fn published_bakes(world: &mut World) -> Vec<sl_client_bevy::Uuid> {
    world
        .get_resource::<sl_viewer_world_avatar::bake_publish::OwnBakePublish>()
        .map(sl_viewer_world_avatar::bake_publish::OwnBakePublish::published)
        .unwrap_or_default()
}

/// The own L$ balance as the status bar shows it.
fn balance(world: &mut World) -> Option<i64> {
    world
        .get_resource::<AgentBalance>()
        .and_then(AgentBalance::linden_dollars)
}

/// The scene's outstanding work by bucket, across every asset store and
/// queue — what the screenshot mode and the full-stack harness wait on.
fn scene_work(world: &mut World) -> BTreeMap<String, u64> {
    let mut state = SystemState::<SceneQuiescence<'_, '_>>::new(world);
    state.get(world).map_or_else(
        |_error| BTreeMap::new(),
        |scene| {
            scene
                .breakdown()
                .into_iter()
                .map(|(bucket, count)| (bucket, u64::try_from(count).unwrap_or(u64::MAX)))
                .collect()
        },
    )
}
