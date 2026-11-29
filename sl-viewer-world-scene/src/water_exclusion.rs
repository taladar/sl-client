//! Water-exclusion surfaces (`viewer-water-exclusion`): the modern successor to
//! the legacy "invisiprim". A prim face textured with one of the alpha-gradient
//! sentinels ([`sl_client_bevy::TextureFace::is_water_exclusion`]) punches a hole
//! in the water plane where it is, so boat / dock content keeps its hull interior
//! dry. This ports the reference viewer's `LLDrawPoolWaterExclusion` /
//! `doWaterExclusionMask` / `exclusionTex` mechanism.
//!
//! **The reference.** The reference repurposed the old invisiprim draw pool
//! (`PASS_INVISIBLE`) into a dedicated water-exclusion pass. Just before the water
//! is drawn it renders the exclusion faces into a screen-space `R8`
//! `mWaterExclusionMask` (cleared white = "water here", faces drawn black), then
//! the water fragment shader samples that mask and `discard`s the sea where it
//! reads black (`class3/environment/waterF.glsl`, `if (water_mask < 1) discard`).
//! Crucially the modern pass only excludes **water** — unlike the legacy
//! invisiprim it no longer occludes avatars, objects, or the sky. This viewer
//! follows the modern reference exactly (water exclusion only), per the
//! support-legacy-content policy of matching today's reference: the legacy
//! avatar/sky occlusion is deliberately **not** reproduced.
//!
//! **This port.** Bevy 0.19's renderer has no render-graph, and the water surface
//! is drawn in the main pass's transparent phase, so a `PostProcess`-style system
//! would run too late to feed it. Instead a dedicated **mask camera** — slaved to
//! the main [`ViewerCamera`]'s pose and projection and rendered first
//! (`order = -1`) into an `R8` [`Image`] target — renders only the exclusion faces
//! (routed onto [`WATER_EXCLUSION_LAYER`], invisible to every ordinary view) as
//! flat black on a white clear. That image is bound into the shared
//! [`WaterMaterial`]'s `exclusion_mask` slot, and `water.wesl` samples it by the
//! fragment's screen position and discards the sea where it reads black. Because
//! the mask is a 2-D silhouette (rendered double-sided), it excludes the sea from
//! every viewing angle, including looking down into an open hull.
//!
//! **Simplification vs. the reference.** The reference depth-tests the exclusion
//! faces against the scene depth so a hull hidden behind opaque geometry does not
//! mark the mask. The mask camera here has its own (exclusion-only) depth buffer
//! and cannot read the main scene depth before the main pass runs, so an exclusion
//! surface occluded by nearer opaque geometry still marks the mask — wrongly
//! excluding water beyond it. That needs an exclusion surface to sit behind opaque
//! geometry *and* have visible water past it, a rare combination; documented and
//! left for a later pass.

use bevy::app::Propagate;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureFormat};
use bevy::window::PrimaryWindow;
use sl_client_bevy::WaterMaterial;

use crate::water::WaterState;
use sl_viewer_kit::face_material::FaceMaterial;
use sl_viewer_kit::probe_layers::WATER_EXCLUSION_LAYER;
use sl_viewer_world_api::{ViewerCamera, WorldPhase};
use sl_viewer_world_objects::material_cache::SharedFaceMaterial;
use sl_viewer_world_objects::objects::FaceTextureDebug;

/// The water-exclusion mask's own scheduling (`viewer-water-exclusion`): the
/// mask camera and render target, and the three systems that fill and bind it.
///
/// The mask camera is slaved to the main view, so it orders against
/// [`WorldPhase::CameraPositioned`] — the mask must line up with what the water
/// samples it against.
#[derive(Debug, Default)]
pub struct WaterExclusionPlugin;

impl Plugin for WaterExclusionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_water_exclusion).add_systems(
            Update,
            (
                // Route faces textured with the invisiprim-successor sentinel
                // onto the mask layer, slave the mask camera to the main view,
                // and bind the finished mask into the water material.
                convert_water_exclusion_faces,
                sync_water_exclusion_camera.after(WorldPhase::CameraPositioned),
                gate_water_exclusion_mask,
            ),
        );
    }
}

/// The mask camera's render order: below the main camera's default `0` so the mask
/// is finished before the main pass's water fragments sample it (the same slot the
/// reflection-probe capture cameras use — they target their own images, so there
/// is no same-target ordering ambiguity).
const MASK_CAMERA_ORDER: isize = -1;

/// The mask render-target size used before the first window is seen (a harmless
/// fallback; [`sync_water_exclusion_camera`] resizes it to the window each frame).
const FALLBACK_MASK_SIZE: (u32, u32) = (1280, 720);

/// Marks a face entity that has been converted into a water-exclusion surface, so
/// [`convert_water_exclusion_faces`] processes each face only once.
#[derive(Debug, Component)]
pub(crate) struct WaterExclusionFace;

/// Marks the mask camera, so [`sync_water_exclusion_camera`] can slave it to the
/// main [`ViewerCamera`].
#[derive(Debug, Component)]
pub(crate) struct WaterExclusionCamera;

/// The water-exclusion render assets: the screen-space mask [`Image`] the mask
/// camera draws into and the water shader samples, and the flat-black material
/// every exclusion face wears in that mask pass.
#[derive(Debug, Resource)]
pub(crate) struct WaterExclusionMask {
    /// The `R8` mask render target (white = water, black = exclusion), sized to the
    /// window by [`sync_water_exclusion_camera`].
    image: Handle<Image>,
    /// The flat-black unlit material an exclusion face renders with on the mask
    /// camera (shared by every exclusion face).
    material: Handle<StandardMaterial>,
    /// A 1×1 white mask, "water everywhere": what the water samples while no
    /// exclusion face exists and the mask camera is off.
    everywhere: Handle<Image>,
}

/// Startup: create the mask render target and the flat-black exclusion material,
/// and spawn the mask camera (slaved to the main view by
/// [`sync_water_exclusion_camera`]).
pub(crate) fn setup_water_exclusion(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (width, height) = windows.single().map_or(FALLBACK_MASK_SIZE, |window| {
        (
            window.physical_width().max(1),
            window.physical_height().max(1),
        )
    });
    // A single-channel mask: 1 (white clear) = water present, 0 (black faces) =
    // exclusion. `new_target_texture` sets the render-attachment + sampled usages.
    let image = images.add(Image::new_target_texture(
        width,
        height,
        TextureFormat::R8Unorm,
        None,
    ));
    // Flat black, unlit, double-sided: an exclusion face fills its whole silhouette
    // in the mask (both hull sides) regardless of the (unlit) lighting, matching the
    // reference's double-sided invisiprim batches (`LLGLDisable cullface`).
    let material = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        unlit: true,
        double_sided: true,
        cull_mode: None,
        ..default()
    });

    commands.spawn((
        WaterExclusionCamera,
        Camera3d::default(),
        Camera {
            // White clear = "water everywhere"; the exclusion faces paint the holes.
            clear_color: ClearColorConfig::Custom(Color::WHITE),
            order: MASK_CAMERA_ORDER,
            // Off until an exclusion face exists (`gate_water_exclusion_mask`).
            is_active: false,
            ..default()
        },
        RenderTarget::Image(image.clone().into()),
        // Matches the main camera's near/far; the fov and aspect are slaved each
        // frame by `sync_water_exclusion_camera` (and Bevy derives the aspect from
        // the window-sized target).
        Projection::Perspective(PerspectiveProjection {
            near: 0.02,
            far: 4096.0,
            ..default()
        }),
        Transform::default(),
        // Only the exclusion faces live on this layer, so this camera renders
        // nothing else, and no ordinary view renders the exclusion faces.
        RenderLayers::layer(WATER_EXCLUSION_LAYER),
        // The target is single-sampled.
        Msaa::Off,
        // No tone mapping: the mask is a raw coverage signal, not a colour image.
        Tonemapping::None,
        bevy::core_pipeline::tonemapping::DebandDither::Disabled,
        Name::new("water-exclusion-mask-camera"),
    ));

    let everywhere = images.add(crate::water::white_mask_image());
    commands.insert_resource(WaterExclusionMask {
        image,
        material,
        everywhere,
    });
}

/// Convert a newly-spawned or re-textured face into a water-exclusion surface: drop
/// its visible material and route it onto [`WATER_EXCLUSION_LAYER`] wearing the
/// flat-black mask material, so it is invisible in every ordinary view and shows up
/// only in the mask.
///
/// Runs on `Changed<FaceTextureDebug>` (which includes the initial spawn), so it
/// catches a face that ships as an exclusion surface as well as one scripted into
/// the invisiprim texture. Reverting an exclusion face *back* to an ordinary
/// texture in place is not handled (it would need the full material rebuild path) —
/// a rare case, documented; a re-rez rebuilds the face and picks up the change.
///
/// The conversion is queued as a world command that re-checks the entity exists at
/// apply time: an object rebuild despawns and respawns its faces on an update, so a
/// face this query matched can be despawned by `update_objects` before the command
/// buffer flushes (both run in `Update`); a plain `commands.entity(..)` would then
/// panic on the dead entity. The respawned face is caught again next frame.
#[expect(
    clippy::type_complexity,
    reason = "a Bevy query of newly-textured faces not yet converted to exclusion surfaces"
)]
pub(crate) fn convert_water_exclusion_faces(
    mut commands: Commands,
    faces: Query<
        (Entity, &FaceTextureDebug),
        (Changed<FaceTextureDebug>, Without<WaterExclusionFace>),
    >,
    mask: Option<Res<WaterExclusionMask>>,
) {
    let Some(mask) = mask else {
        return;
    };
    for (entity, debug) in &faces {
        if !debug.0.is_water_exclusion() {
            continue;
        }
        let material = mask.material.clone();
        commands.queue(move |world: &mut World| {
            let Ok(mut face) = world.get_entity_mut(entity) else {
                // Despawned between the query and now (object rebuilt this frame);
                // the respawned face is converted next frame.
                return;
            };
            face.remove::<MeshMaterial3d<FaceMaterial>>();
            face.remove::<SharedFaceMaterial>();
            face.insert((
                MeshMaterial3d(material),
                // A face's own `Propagate` overrides the layer its object root
                // propagates down (the HUD-attachment precedent), so this face
                // leaves the main / probe layers for the exclusion layer alone.
                Propagate(RenderLayers::layer(WATER_EXCLUSION_LAYER)),
                WaterExclusionFace,
            ));
        });
    }
}

/// Slave the mask camera to the main [`ViewerCamera`] (pose + projection) and keep
/// the mask target sized to the window, so the mask lines up pixel-for-pixel with
/// the main view the water samples it against.
///
/// Reads the main camera's **`Transform`**, not its `GlobalTransform`: propagation
/// runs in `PostUpdate`, so `.after(WorldPhase::CameraPositioned)` orders this
/// system after the pose is written but the `GlobalTransform` it would read is
/// still last frame's. Copying that would render the mask from a different
/// viewpoint than the main view it must line up with, pixel-for-pixel, this frame.
/// Both cameras are top-level entities (spawned with no parent), so the copy is a
/// plain `Transform` → `Transform` assignment and stays exact.
#[expect(
    clippy::type_complexity,
    reason = "a Bevy query pairing the main camera's pose and projection, kept disjoint \
              from the mask camera it is copied onto"
)]
pub(crate) fn sync_water_exclusion_camera(
    main: Query<(&Transform, &Projection), (With<ViewerCamera>, Without<WaterExclusionCamera>)>,
    mut mask_camera: Query<(&mut Transform, &mut Projection), With<WaterExclusionCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mask: Option<Res<WaterExclusionMask>>,
    mut images: ResMut<Assets<Image>>,
) {
    let (Ok((main_transform, main_projection)), Ok((mut mask_transform, mut mask_projection))) =
        (main.single(), mask_camera.single_mut())
    else {
        return;
    };
    // Guard both copies so a parked camera stops dirtying the mask camera every
    // frame (an unconditional write re-extracts its view each frame).
    // `Projection` has no `PartialEq` (its `Custom` variant is a boxed trait
    // object), so compare the clip matrices — they capture everything the mask
    // render sees of the projection.
    mask_transform.set_if_neq(*main_transform);
    if mask_projection.get_clip_from_view() != main_projection.get_clip_from_view() {
        *mask_projection = main_projection.clone();
    }

    let (Some(mask), Ok(window)) = (mask, windows.single()) else {
        return;
    };
    let (width, height) = (
        window.physical_width().max(1),
        window.physical_height().max(1),
    );
    if let Some(mut image) = images.get_mut(&mask.image)
        && (image.width() != width || image.height() != height)
    {
        image.resize(Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        });
    }
}

/// Run the mask camera only while an exclusion face exists, and bind into the
/// shared [`WaterMaterial`] what the water should sample: the camera's mask
/// then, the white "water everywhere" image otherwise.
///
/// The mask camera is a whole 3-D view of its own, prepass, GPU preprocessing
/// and indirect-draw builds included, and with nothing on its layer it drew a
/// white clear every frame: most scenes have no exclusion face. Its target
/// keeps whatever it last held while the camera is off (stale holes, or
/// nothing at all before its first render), so the water does not sample it
/// then. Both switch in the same frame: the activated camera renders before
/// the main pass whose water reads its mask (`MASK_CAMERA_ORDER`). Each is
/// written only on a change, so an unchanged frame re-extracts neither the
/// camera nor the material.
pub(crate) fn gate_water_exclusion_mask(
    water: Option<Res<WaterState>>,
    mask: Option<Res<WaterExclusionMask>>,
    faces: Query<(), With<WaterExclusionFace>>,
    mut camera: Query<&mut Camera, With<WaterExclusionCamera>>,
    mut materials: ResMut<Assets<WaterMaterial>>,
) {
    let Some(mask) = mask else {
        return;
    };
    let excluding = !faces.is_empty();
    if let Ok(mut camera) = camera.single_mut()
        && camera.is_active != excluding
    {
        camera.is_active = excluding;
    }
    let Some(water) = water else {
        return;
    };
    let sampled = if excluding {
        &mask.image
    } else {
        &mask.everywhere
    };
    let stale = materials
        .get(water.material())
        .is_some_and(|material| material.exclusion_mask != *sampled);
    if stale && let Some(mut material) = materials.get_mut(water.material()) {
        material.exclusion_mask = sampled.clone();
    }
}

#[cfg(test)]
mod tests {
    use bevy::app::Propagate;
    use bevy::camera::visibility::RenderLayers;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{TextureKey, Uuid};
    use sl_proto::{IMG_ALPHA_GRAD, TextureFace};

    use super::{
        WaterExclusionCamera, WaterExclusionFace, WaterExclusionMask,
        convert_water_exclusion_faces, gate_water_exclusion_mask, sync_water_exclusion_camera,
    };
    use crate::water::{WaterState, default_water_params, white_mask_image};
    use sl_client_bevy::WaterMaterial;
    use sl_viewer_kit::face_material::FaceMaterial;
    use sl_viewer_kit::probe_layers::WATER_EXCLUSION_LAYER;
    use sl_viewer_world_api::ViewerCamera;
    use sl_viewer_world_objects::material_cache::SharedFaceMaterial;
    use sl_viewer_world_objects::objects::FaceTextureDebug;

    /// A face carrying the invisiprim-successor sentinel is converted into a
    /// water-exclusion surface: it loses its visible material, gains the flat-black
    /// mask material, is routed onto [`WATER_EXCLUSION_LAYER`] via its own
    /// `Propagate`, and is marked so it is only processed once. A plain face is left
    /// untouched.
    #[test]
    fn converts_only_sentinel_faces() {
        let mut app = App::new();
        app.insert_resource(WaterExclusionMask {
            image: Handle::default(),
            material: Handle::default(),
            everywhere: Handle::default(),
        });
        app.add_systems(Update, convert_water_exclusion_faces);

        // An exclusion face (ships with the invisiprim-successor sentinel) and a
        // plain textured face, both spawned as ordinary faces first.
        let exclusion = app
            .world_mut()
            .spawn((
                FaceTextureDebug(TextureFace::new(TextureKey::from(IMG_ALPHA_GRAD))),
                MeshMaterial3d(Handle::<FaceMaterial>::default()),
                SharedFaceMaterial,
            ))
            .id();
        let plain = app
            .world_mut()
            .spawn((
                FaceTextureDebug(TextureFace::new(TextureKey::from(Uuid::from_u128(0xabcd)))),
                MeshMaterial3d(Handle::<FaceMaterial>::default()),
            ))
            .id();

        app.update();

        // The exclusion face is diverted: no visible material, the mask material and
        // the exclusion layer, and the once-only marker.
        let exclusion_ref = app.world().entity(exclusion);
        assert!(exclusion_ref.contains::<WaterExclusionFace>());
        assert!(exclusion_ref.contains::<MeshMaterial3d<StandardMaterial>>());
        assert!(!exclusion_ref.contains::<MeshMaterial3d<FaceMaterial>>());
        assert!(!exclusion_ref.contains::<SharedFaceMaterial>());
        assert_eq!(
            exclusion_ref
                .get::<Propagate<RenderLayers>>()
                .map(|propagate| propagate.0.clone()),
            Some(RenderLayers::layer(WATER_EXCLUSION_LAYER)),
        );

        // The plain face is untouched.
        let plain_ref = app.world().entity(plain);
        assert!(!plain_ref.contains::<WaterExclusionFace>());
        assert!(plain_ref.contains::<MeshMaterial3d<FaceMaterial>>());
    }

    /// The mask must render from the *same* viewpoint as the main view it is
    /// sampled against, this frame — so the sync copies the main camera's
    /// current-frame `Transform`, not the `GlobalTransform` propagation only
    /// refreshes in `PostUpdate` (a frame behind whenever the camera moves).
    ///
    /// Stage a main camera whose two poses disagree and check the mask camera
    /// followed the `Transform`.
    #[test]
    fn slaves_the_mask_to_the_current_frame_pose() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .add_systems(Update, sync_water_exclusion_camera);

        // This frame's pose, as `position_camera` just wrote it, against last
        // frame's as propagation left the `GlobalTransform`.
        let current = Transform::from_xyz(7.0, 8.0, 9.0)
            .with_rotation(Quat::from_rotation_y(core::f32::consts::FRAC_PI_3));
        let stale = Transform::from_xyz(-7.0, -8.0, -9.0);
        app.world_mut().spawn((
            ViewerCamera,
            current,
            GlobalTransform::from(stale),
            Projection::default(),
        ));
        let mask = app
            .world_mut()
            .spawn((
                WaterExclusionCamera,
                Transform::default(),
                Projection::default(),
            ))
            .id();

        app.update();

        assert_eq!(
            app.world().entity(mask).get::<Transform>().copied(),
            Some(current),
            "the mask camera rides this frame's main-camera pose",
        );
    }

    /// The mask camera runs only while an exclusion face exists, and the water
    /// samples its mask only then: with none it samples the white "water
    /// everywhere" image, never the camera's target, which holds whatever the
    /// camera drew last. A face arriving turns both on in the same frame, and
    /// its going turns both off again.
    #[test]
    fn the_mask_camera_runs_only_while_an_exclusion_face_exists() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<WaterMaterial>>()
            .add_systems(Update, gate_water_exclusion_mask);
        let (image, everywhere) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            (
                images.add(white_mask_image()),
                images.add(white_mask_image()),
            )
        };
        let material = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let placeholder = images.add(white_mask_image());
            let water = WaterMaterial {
                params: default_water_params(),
                normal_map: placeholder.clone(),
                normal_map_next: placeholder.clone(),
                exclusion_mask: placeholder.clone(),
                scene_depth: placeholder,
            };
            app.world_mut()
                .resource_mut::<Assets<WaterMaterial>>()
                .add(water)
        };
        app.insert_resource(WaterState::material_only(material.clone()))
            .insert_resource(WaterExclusionMask {
                image: image.clone(),
                material: Handle::default(),
                everywhere: everywhere.clone(),
            });
        let camera = app
            .world_mut()
            .spawn((
                WaterExclusionCamera,
                Camera {
                    is_active: false,
                    ..default()
                },
            ))
            .id();
        let state = |app: &App| {
            let active = app
                .world()
                .entity(camera)
                .get::<Camera>()
                .is_some_and(|camera| camera.is_active);
            let sampled = app
                .world()
                .resource::<Assets<WaterMaterial>>()
                .get(&material)
                .map(|water| water.exclusion_mask.clone());
            (active, sampled)
        };

        app.update();
        assert_eq!(state(&app), (false, Some(everywhere.clone())), "no face");

        let face = app.world_mut().spawn(WaterExclusionFace).id();
        app.update();
        assert_eq!(state(&app), (true, Some(image)), "a face");

        app.world_mut().entity_mut(face).despawn();
        app.update();
        assert_eq!(state(&app), (false, Some(everywhere)), "the face gone");
    }
}
