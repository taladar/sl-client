//! The RLVa vision spheres (`@setsphere`): post-process passes over the
//! finished world frame, one per sphere an object holds, in the order the
//! objects took them.
//!
//! What a sphere is — its mode, origin, distances, strengths and parameters,
//! and how a change tweens — is `sl_rlv`'s `RlvVision`, kept up to date by the
//! RLV layer in `sl_viewer_world_api::rlv::RlvVisionEffects`. This module only
//! draws it: every frame it resolves the spheres at the current time into
//! [`RlvSpheres`] on the viewer camera (the origin read off the own avatar or
//! the camera, after transform propagation), and the render world runs each
//! pass of each sphere over the post-process chain, after the tone mapper and
//! the glow — where the reference's `LLVisualEffect` stack runs them, on a
//! display-referred frame.
//!
//! A blur sphere is two passes, one along each screen axis, each reading what
//! the one before wrote, so the result is a blur in both directions. The
//! reference intends the same but binds the same source for both of its
//! passes, so only its vertical pass reaches the screen; this draws what it
//! meant rather than what it does.
//!
//! The reference is `RlvSphereEffect` in `rlveffects.cpp` and the shader
//! `rlvF.glsl`, ported in `rlv_sphere.wesl`.

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::core_pipeline::Core3dSystems;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::Core3d;
use bevy::ecs::query::QueryItem;
use bevy::ecs::system::lifetimeless::Read;
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, DynamicUniformBuffer, FilterMode, FragmentState, Operations,
    PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType,
    SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_component::SyncComponent;
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{GpuResourceAppExt as _, Render, RenderApp, RenderStartup, RenderSystems};
use sl_client_bevy::SlIdentity;
use sl_rlv::{RlvSphereFrame, RlvSphereOrigin};
use sl_viewer_world_api::rlv::RlvVisionEffects;
use sl_viewer_world_api::{AvatarState, ViewerCamera};

use crate::glow::SlGlowPass;

/// The internal handle the sphere shader (`rlv_sphere.wesl`) is loaded under.
const SPHERE_SHADER_HANDLE: Handle<Shader> = uuid_handle!("9d4e27b1-6c35-4f8a-b2e0-51a7c39d84f6");

/// One pass of one sphere, as the shader reads it (`RlvSpherePass` in
/// `rlv_sphere.wesl`).
#[derive(Debug, Clone, Copy, PartialEq, ShaderType)]
pub struct RlvSpherePass {
    /// World-from-clip, to rebuild a pixel's world position from its depth.
    world_from_clip: Mat4,
    /// The sphere's origin, world space (xyz) + padding.
    origin: Vec4,
    /// The camera's world position (xyz) + padding.
    camera: Vec4,
    /// `valuemin`, `distmin`, `valuemax`, `distmax` (`rlvEffectParam2`).
    ramp: Vec4,
    /// The mode's parameters (`rlvEffectParam4`).
    params: Vec4,
    /// Keep `valuemin` below `distmin` (x) and `valuemax` beyond `distmax`
    /// (y), as 0 or 1 (`rlvEffectParam3`).
    extend: Vec2,
    /// The blur direction of this pass, pixels (`rlvEffectParam5`).
    blur_direction: Vec2,
    /// The frame's size in pixels; filled in by the render world, which knows
    /// the size of the target it draws into.
    screen_res: Vec2,
    /// The mode's shader number (`rlvEffectMode`).
    mode: u32,
    /// The camera's far clip, metres.
    far_plane: f32,
}

/// The sphere passes to draw over this camera's frame, in order. On the viewer
/// camera; empty while no object holds `@setsphere`.
#[derive(Debug, Component, Clone, Default, PartialEq)]
pub struct RlvSpheres {
    /// The passes, in drawing order.
    pub passes: Vec<RlvSpherePass>,
}

impl SyncComponent<RenderApp> for RlvSpheres {
    type Target = Self;
}

impl ExtractComponent<RenderApp> for RlvSpheres {
    type QueryData = Read<Self>;
    type QueryFilter = With<Camera>;
    type Out = Self;

    fn extract_component(item: QueryItem<'_, '_, Self::QueryData>) -> Option<Self::Out> {
        (!item.passes.is_empty()).then(|| item.clone())
    }
}

/// Where a sphere is seen from: the camera's pose and lens.
#[derive(Debug, Clone, Copy)]
struct SphereView {
    /// World-from-clip of the camera.
    world_from_clip: Mat4,
    /// The camera's world position.
    camera: Vec3,
    /// The own avatar's position, if it is in the scene.
    avatar: Option<Vec3>,
    /// The camera's far clip, metres.
    far_plane: f32,
}

/// The passes one sphere is drawn as: one, or two for a blur (along x, then
/// along y).
fn sphere_passes(sphere: &RlvSphereFrame, view: &SphereView) -> Vec<RlvSpherePass> {
    // The reference falls back to the agent's position with no avatar; here
    // the camera is what is known without one.
    let origin = if sphere.origin == RlvSphereOrigin::Camera {
        view.camera
    } else {
        view.avatar.unwrap_or(view.camera)
    };
    let [p0, p1, p2, p3] = sphere.params;
    let pass = RlvSpherePass {
        world_from_clip: view.world_from_clip,
        origin: origin.extend(1.0),
        camera: view.camera.extend(1.0),
        ramp: Vec4::new(
            sphere.value_min,
            sphere.dist_min,
            sphere.value_max,
            sphere.dist_max,
        ),
        params: Vec4::new(p0, p1, p2, p3),
        extend: Vec2::new(
            if sphere.keep_below_min { 1.0 } else { 0.0 },
            if sphere.keep_beyond_max { 1.0 } else { 0.0 },
        ),
        blur_direction: Vec2::ZERO,
        screen_res: Vec2::ONE,
        mode: sphere.mode.shader_index(),
        far_plane: view.far_plane,
    };
    if sphere.mode.is_blur() {
        vec![
            RlvSpherePass {
                blur_direction: Vec2::X,
                ..pass
            },
            RlvSpherePass {
                blur_direction: Vec2::Y,
                ..pass
            },
        ]
    } else {
        vec![pass]
    }
}

/// Resolve the spheres in force at this moment into the viewer camera's
/// [`RlvSpheres`]: every tween at the current time, the origin read from
/// this frame's propagated transforms.
fn update_rlv_spheres(
    mut commands: Commands,
    effects: Option<Res<RlvVisionEffects>>,
    time: Res<Time<Real>>,
    identity: Option<Res<SlIdentity>>,
    avatars: Option<Res<AvatarState>>,
    globals: Query<&GlobalTransform>,
    mut cameras: Query<
        (
            Entity,
            &GlobalTransform,
            &Projection,
            Option<&mut RlvSpheres>,
        ),
        With<ViewerCamera>,
    >,
) {
    let spheres = effects.map_or_else(Vec::new, |effects| {
        effects.vision.spheres(RlvVisionEffects::now(&time))
    });
    let avatar = identity
        .and_then(|identity| identity.agent_id)
        .zip(avatars)
        .and_then(|(agent, avatars)| avatars.root_entity_of(agent))
        .and_then(|entity| globals.get(entity).ok())
        .map(GlobalTransform::translation);
    for (entity, camera_transform, projection, current) in &mut cameras {
        let view = SphereView {
            world_from_clip: projection
                .get_clip_from_view()
                .mul_mat4(&camera_transform.to_matrix().inverse())
                .inverse(),
            camera: camera_transform.translation(),
            avatar,
            far_plane: projection.far(),
        };
        let passes: Vec<_> = spheres
            .iter()
            .flat_map(|sphere| sphere_passes(sphere, &view))
            .collect();
        match current {
            Some(mut current) => {
                current.set_if_neq(RlvSpheres { passes });
            }
            None if passes.is_empty() => {}
            None => {
                commands.entity(entity).insert(RlvSpheres { passes });
            }
        }
    }
}

/// The plugin: the per-frame sphere resolution, its extraction, and the
/// render-world passes.
#[derive(Debug, Default)]
pub struct RlvSpherePlugin;

impl Plugin for RlvSpherePlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, SPHERE_SHADER_HANDLE, "rlv_sphere.wesl", |source, _| {
            Shader::from_wesl(source, "embedded://sl_viewer_world_scene/rlv_sphere.wesl")
        });
        app.add_plugins(ExtractComponentPlugin::<RlvSpheres>::default())
            // After propagation, so the origin and the camera are where this
            // frame draws them.
            .add_systems(
                PostUpdate,
                update_rlv_spheres.after(TransformSystems::Propagate),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_gpu_resource::<SpecializedRenderPipelines<RlvSpherePipeline>>()
            .add_systems(RenderStartup, init_sphere_pipeline)
            .add_systems(
                Render,
                (
                    prepare_sphere_pipelines.in_set(RenderSystems::Prepare),
                    prepare_sphere_uniforms.in_set(RenderSystems::PrepareResources),
                ),
            )
            .add_systems(
                Core3d,
                rlv_sphere_system
                    .in_set(Core3dSystems::PostProcess)
                    // The last of the viewer's post-processes, as the reference
                    // runs its visual effects after its glow.
                    .after(SlGlowPass),
            );
    }
}

/// The sphere pipeline's global data.
#[derive(Resource)]
struct RlvSpherePipeline {
    /// The bind-group layout (pass uniform, frame, sampler, depth).
    layout: BindGroupLayoutDescriptor,
    /// A bilinear, clamped sampler, as the reference binds its source with.
    sampler: Sampler,
    /// The shared fullscreen-triangle vertex shader.
    fullscreen_shader: FullscreenShader,
}

/// Build the sphere pipeline's shared data once, in the render world.
fn init_sphere_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    fullscreen_shader: Res<FullscreenShader>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "rlv_sphere_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<RlvSpherePass>(true),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_depth_2d_multisampled(),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("rlv_sphere_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    commands.insert_resource(RlvSpherePipeline {
        layout,
        sampler,
        fullscreen_shader: fullscreen_shader.clone(),
    });
    commands.insert_resource(RlvSphereUniforms::default());
}

impl SpecializedRenderPipeline for RlvSpherePipeline {
    type Key = TextureFormat;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("rlv_sphere_pipeline".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: SPHERE_SHADER_HANDLE,
                targets: vec![Some(ColorTargetState {
                    format: key,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    }
}

/// The specialized pipeline id for a view.
#[derive(Component)]
struct RlvSpherePipelineId(CachedRenderPipelineId);

/// Specialize the sphere pipeline for each view drawing spheres.
fn prepare_sphere_pipelines(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    mut pipelines: ResMut<SpecializedRenderPipelines<RlvSpherePipeline>>,
    pipeline: Res<RlvSpherePipeline>,
    // `RlvSpheres` is extracted onto cameras only.
    views: Query<(Entity, &ExtractedView), With<RlvSpheres>>,
) {
    for (entity, view) in &views {
        let id = pipelines.specialize(&pipeline_cache, &pipeline, view.target_format);
        commands.entity(entity).insert(RlvSpherePipelineId(id));
    }
}

/// Every view's sphere passes, written into one dynamic uniform buffer.
#[derive(Resource, Default)]
struct RlvSphereUniforms {
    /// The rows, rewritten every frame.
    buffer: DynamicUniformBuffer<RlvSpherePass>,
}

/// The offsets of a view's passes in [`RlvSphereUniforms`], in drawing order.
#[derive(Component)]
struct RlvSphereOffsets(Vec<u32>);

/// Write every view's passes into the uniform buffer, with the frame size
/// each is drawn at.
fn prepare_sphere_uniforms(
    mut commands: Commands,
    mut uniforms: ResMut<RlvSphereUniforms>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    views: Query<(Entity, &RlvSpheres, &ViewTarget)>,
) {
    uniforms.buffer.clear();
    for (entity, spheres, target) in &views {
        let size = target.main_texture().size();
        let screen_res = UVec2::new(size.width, size.height).as_vec2();
        let offsets = spheres
            .passes
            .iter()
            .map(|pass| {
                uniforms.buffer.push(&RlvSpherePass {
                    screen_res,
                    ..*pass
                })
            })
            .collect();
        commands.entity(entity).insert(RlvSphereOffsets(offsets));
    }
    uniforms.buffer.write_buffer(&render_device, &render_queue);
}

/// Draw a view's sphere passes over the post-process chain, each reading what
/// the one before it wrote.
fn rlv_sphere_system(
    // `RlvSpheres` is extracted only while there are spheres: the offsets and
    // pipeline id the frame they went away left behind are not to be drawn.
    view: ViewQuery<
        (
            &ViewTarget,
            &RlvSpherePipelineId,
            &RlvSphereOffsets,
            &ViewDepthStencilTexture,
        ),
        With<RlvSpheres>,
    >,
    pipeline_cache: Res<PipelineCache>,
    pipeline_res: Res<RlvSpherePipeline>,
    uniforms: Res<RlvSphereUniforms>,
    mut ctx: RenderContext,
) {
    let (view_target, pipeline_id, offsets, view_depth) = view.into_inner();
    let Some(pipeline) = pipeline_cache.get_render_pipeline(pipeline_id.0) else {
        return;
    };
    let Some(uniform_binding) = uniforms.buffer.binding() else {
        return;
    };
    let Some(depth_view) = view_depth
        .attachment
        .depth_stencil_views()
        .depth_only_view()
    else {
        return;
    };
    let layout = pipeline_cache.get_bind_group_layout(&pipeline_res.layout);
    for &offset in &offsets.0 {
        let post_process = view_target.post_process_write();
        let bind_group = ctx.render_device().create_bind_group(
            "rlv_sphere_bind_group",
            &layout,
            &BindGroupEntries::sequential((
                uniform_binding.clone(),
                post_process.source,
                &pipeline_res.sampler,
                depth_view,
            )),
        );
        let pass_descriptor = RenderPassDescriptor {
            label: Some("rlv_sphere_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_process.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        };
        let mut render_pass = ctx.begin_tracked_render_pass(pass_descriptor);
        render_pass.set_render_pipeline(pipeline);
        render_pass.set_bind_group(0, &bind_group, &[offset]);
        render_pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests;
