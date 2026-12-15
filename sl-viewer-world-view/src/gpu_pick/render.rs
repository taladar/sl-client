//! The GPU pick pass's **render-world half**: the two specialized pipelines
//! (static / skinned over Bevy's mesh vertex layouts), the per-submission
//! prepare (dynamic per-draw uniforms + bind groups against this frame's
//! post-swap `SkinUniforms.current_buffer`), and the pass encoding — a tiny
//! [`super::CROP_SIZE`]² `Rgba32Uint` + `Depth32Float` render late in the
//! `Core3d` stream, **after** the GPU-avatar compute wrote this frame's
//! palettes (§6.3: the ID buffer reads the same palette buffer the visible
//! pass reads, so there is no second source of truth to drift).

use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::SkinUniforms;
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction, DepthBiasState,
    DepthStencilState, DynamicUniformBuffer, Extent3d, FragmentState, LoadOp, Operations,
    PipelineCache, PrimitiveState, PrimitiveTopology, RenderPassColorAttachment,
    RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipelineDescriptor, ShaderStages,
    ShaderType, SpecializedMeshPipeline, SpecializedMeshPipelineError, SpecializedMeshPipelines,
    StencilState, StoreOp, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
    TextureView, TextureViewDescriptor, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderStartup, RenderSystems};

use super::{CROP_SIZE, GpuPickSubmission, GpuPickTargets, GpuPickWarmSet, PICK_SHADER_HANDLE};

/// The ID target's texel format: `(tag, depth bits, sequence, 0)`.
const ID_FORMAT: TextureFormat = TextureFormat::Rgba32Uint;

/// The pick depth attachment's format.
const DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;

/// One per-draw uniform row (dynamic offsets into one buffer).
#[derive(Clone, Copy, ShaderType)]
struct GpuPickUniform {
    /// Static: the entity's world transform; skinned: unused (the palette
    /// supplies it).
    world_from_local: Mat4,
    /// The submission's cropped `clip_from_world`, applied to the world
    /// position on the GPU rather than folded into one matrix with
    /// `world_from_local` here: see [`GpuPickItem::world_from_local`].
    ///
    /// [`GpuPickItem::world_from_local`]: super::GpuPickItem::world_from_local
    clip_from_world: Mat4,
    /// The encoded pick tag.
    tag: u32,
    /// The submission sequence.
    sequence: u32,
    /// Skinned: the entity's first palette row in the skin buffer.
    skin_base: u32,
    /// Padding to a 16-byte boundary.
    pad: u32,
}

/// The pipeline-variant key: one static and one skinned pipeline per mesh
/// vertex layout.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GpuPickKey {
    /// Whether the variant runs the palette-skinning vertex path.
    skinned: bool,
}

/// The pick pipelines' shared state: the two bind-group layouts.
#[derive(Resource)]
struct GpuPickPipeline {
    /// The static variant's layout: the per-draw uniform only.
    static_layout: BindGroupLayoutDescriptor,
    /// The skinned variant's layout: the uniform + the skin palette buffer.
    skinned_layout: BindGroupLayoutDescriptor,
}

impl SpecializedMeshPipeline for GpuPickPipeline {
    type Key = GpuPickKey;

    /// Build the descriptor for one (variant, mesh-layout) pair: position (+
    /// joint indices / weights for the skinned variant) against the mesh's
    /// own vertex layout, the `Rgba32Uint` ID target, reverse-Z depth
    /// (matching the main camera's projection the crop derives from), and no
    /// culling (avatar clothing and prim interiors pick from both sides,
    /// like the CPU ray test did).
    fn specialize(
        &self,
        key: Self::Key,
        layout: &MeshVertexBufferLayoutRef,
    ) -> Result<RenderPipelineDescriptor, SpecializedMeshPipelineError> {
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        let mut shader_defs = Vec::new();
        if key.skinned {
            attributes.push(Mesh::ATTRIBUTE_JOINT_INDEX.at_shader_location(1));
            attributes.push(Mesh::ATTRIBUTE_JOINT_WEIGHT.at_shader_location(2));
            shader_defs.push("SKINNED".into());
        }
        let vertex_layout = layout.0.get_layout(&attributes)?;
        Ok(RenderPipelineDescriptor {
            label: Some(if key.skinned {
                "gpu_pick_pipeline_skinned".into()
            } else {
                "gpu_pick_pipeline_static".into()
            }),
            layout: vec![if key.skinned {
                self.skinned_layout.clone()
            } else {
                self.static_layout.clone()
            }],
            vertex: VertexState {
                shader: PICK_SHADER_HANDLE,
                shader_defs: shader_defs.clone(),
                entry_point: Some("vertex".into()),
                buffers: vec![vertex_layout],
                constants: Vec::new(),
            },
            fragment: Some(FragmentState {
                shader: PICK_SHADER_HANDLE,
                shader_defs,
                entry_point: Some("fragment".into()),
                targets: vec![Some(ColorTargetState {
                    format: ID_FORMAT,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                constants: Vec::new(),
            }),
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            ..Default::default()
        })
    }
}

/// Create the pick bind-group layouts.
fn init_gpu_pick_pipeline(mut commands: Commands) {
    commands.insert_resource(GpuPickPipeline::new());
}

impl GpuPickPipeline {
    /// The two bind-group layouts, as descriptors: building them needs no render
    /// device, which is what lets a test specialize the pipelines.
    fn new() -> Self {
        let static_layout = BindGroupLayoutDescriptor::new(
            "gpu_pick_static_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX_FRAGMENT,
                (uniform_buffer::<GpuPickUniform>(true),),
            ),
        );
        let skinned_layout = BindGroupLayoutDescriptor::new(
            "gpu_pick_skinned_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    uniform_buffer::<GpuPickUniform>(true),
                    storage_buffer_read_only_sized(false, None),
                ),
            ),
        );
        Self {
            static_layout,
            skinned_layout,
        }
    }
}

/// The reusable GPU-side pieces: the per-draw uniform buffer and the (lazily
/// created) depth attachment.
#[derive(Resource, Default)]
struct GpuPickBuffers {
    /// The per-draw uniform rows, rewritten every submission.
    uniforms: DynamicUniformBuffer<GpuPickUniform>,
    /// The pick view's depth attachment, created once.
    depth: Option<TextureView>,
}

/// One prepared draw of this frame's pick pass.
struct PickDraw {
    /// The specialized pipeline (may still be compiling on first use).
    pipeline: CachedRenderPipelineId,
    /// The mesh whose vertex/index slabs to draw.
    mesh: AssetId<Mesh>,
    /// The draw's dynamic offset into the uniform buffer.
    uniform_offset: u32,
    /// Whether to bind the skinned bind group.
    skinned: bool,
}

/// This frame's prepared pick pass, or `None` when no pick was submitted.
/// Taken (consumed) by the first `Core3d` view that encodes it.
#[derive(Resource, Default)]
struct PreparedGpuPick(Option<PreparedPickData>);

/// The data behind [`PreparedGpuPick`].
struct PreparedPickData {
    /// The sequence rendered into the clear color (readback correlation).
    sequence: u32,
    /// The draws under the crop.
    draws: Vec<PickDraw>,
    /// The static variant's bind group.
    static_bind: BindGroup,
    /// The skinned variant's bind group (present when any draw needs it).
    skinned_bind: Option<BindGroup>,
}

/// Pick-tagged meshes awaiting pipeline warming: freshly-rezzed candidates
/// (from [`super::collect_pick_warm_set`], folded in via the extracted
/// [`GpuPickWarmSet`]) whose render asset has not uploaded yet, retried each
/// frame until it lands. Render-world only; drains to empty once every pending
/// mesh is uploaded and its pipeline queued, so steady-state cost is ~0.
#[derive(Resource, Default)]
struct PendingPickWarm(HashSet<(bool, AssetId<Mesh>)>);

/// Kick off compilation of a mesh's pick pipeline the moment it becomes pickable
/// — so `PipelineCache` is already compiling by the time any pick reaches it,
/// eliminating the "first pick may miss while the pick pipeline compiles"
/// latency (warming is tied to **rez**, never deferred to the first pick).
///
/// The main world emits only *newly* pickable / re-meshed candidates
/// ([`super::collect_pick_warm_set`]); this folds them into [`PendingPickWarm`]
/// and, each frame, warms every pending candidate whose mesh has finished
/// uploading — retrying the rest until it does. Uses the *same* [`GpuPickKey`]
/// and the mesh's *real* [`MeshVertexBufferLayoutRef`] (via
/// `RenderAssets<RenderMesh>`) that [`prepare_gpu_pick`] specializes against, so
/// the warmed pipeline is the one an actual pick draws with. `specialize` is a
/// cheap cache lookup once a layout is compiling, so distinct meshes sharing a
/// layout coalesce there; a candidate is dropped from the pending set once its
/// mesh is up and specialized (whether newly compiled or already warm).
fn warm_gpu_pick_pipelines(
    warm_set: Res<GpuPickWarmSet>,
    mut pending: ResMut<PendingPickWarm>,
    pipeline: Option<Res<GpuPickPipeline>>,
    mut specialized: ResMut<SpecializedMeshPipelines<GpuPickPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    meshes: Res<RenderAssets<RenderMesh>>,
) {
    let Some(pipeline) = pipeline else {
        return;
    };
    // Fold this frame's freshly-rezzed candidates into the persistent retry set.
    for &candidate in &warm_set.0 {
        let _inserted = pending.0.insert(candidate);
    }
    if pending.0.is_empty() {
        return;
    }
    // Warm each candidate whose mesh has uploaded; keep the rest to retry.
    pending.0.retain(|&(skinned, mesh_id)| {
        let Some(mesh) = meshes.get(mesh_id) else {
            // Not uploaded to the render world yet — retry next frame.
            return true;
        };
        let key = GpuPickKey { skinned };
        // Kicks off the async compile (a cache lookup if the layout is already
        // warm). A mesh without the variant's attributes returns `Err` — nothing
        // to warm. Either way this candidate is handled once its mesh is up, so
        // drop it from the retry set.
        let _result = specialized.specialize(&pipeline_cache, &pipeline, key, &mesh.layout);
        false
    });
}

/// The render-world handles the pick pass reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the pipeline cache a
/// specialized pipeline is resolved through, the render meshes and their vertex
/// allocator, Bevy's skinning uniforms, the image assets the ID target lives in,
/// and the device / queue the pass is recorded on.
#[derive(bevy::ecs::system::SystemParam)]
struct PickRenderWorld<'w> {
    /// The pipeline cache the specialized pipelines are resolved through.
    pipeline_cache: Res<'w, PipelineCache>,
    /// The render meshes a candidate's layout and buffers come from.
    meshes: Res<'w, RenderAssets<RenderMesh>>,
    /// Where those meshes' vertices and indices live.
    mesh_allocator: Res<'w, MeshAllocator>,
    /// Bevy's skinning uniforms, for a skinned candidate's palette offset.
    skin_uniforms: Res<'w, SkinUniforms>,
    /// The GPU images the ID target view is taken from.
    gpu_images: Res<'w, RenderAssets<GpuImage>>,
    /// The device the textures and bind groups are created on.
    render_device: Res<'w, RenderDevice>,
    /// The queue the uniform writes are recorded on.
    render_queue: Res<'w, RenderQueue>,
}

/// Prepare this frame's pick pass from the extracted submission: specialize
/// the pipelines against each candidate's mesh layout, resolve skinned
/// candidates' palette offsets against **this frame's post-swap**
/// `SkinUniforms` (this system runs in `PrepareBindGroups`, after Bevy's
/// `prepare_skins`), write the per-draw uniforms, and build the bind groups.
fn prepare_gpu_pick(
    submission: Res<GpuPickSubmission>,
    pipeline: Option<Res<GpuPickPipeline>>,
    mut buffers: ResMut<GpuPickBuffers>,
    mut prepared: ResMut<PreparedGpuPick>,
    mut specialized: ResMut<SpecializedMeshPipelines<GpuPickPipeline>>,
    gpu: PickRenderWorld,
) {
    prepared.0 = None;
    if !submission.active {
        return;
    }
    let Some(pipeline) = pipeline else {
        return;
    };

    buffers.uniforms.clear();
    let mut draws = Vec::with_capacity(submission.items.len());
    let mut any_skinned = false;
    for item in &submission.items {
        let Some(mesh) = gpu.meshes.get(item.mesh) else {
            continue;
        };
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            continue;
        }
        let skin_base = if item.skinned {
            match gpu.skin_uniforms.skin_index(MainEntity::from(item.entity)) {
                Some(offset) => offset,
                // Not (yet) registered with Bevy's skin allocator: skip this
                // frame; the next pick re-resolves.
                None => continue,
            }
        } else {
            0
        };
        let key = GpuPickKey {
            skinned: item.skinned,
        };
        let Ok(pipeline_id) =
            specialized.specialize(&gpu.pipeline_cache, &pipeline, key, &mesh.layout)
        else {
            // A mesh without the variant's attributes (e.g. a skinned draw
            // over a mesh missing joint data) cannot be picked; skip it.
            continue;
        };
        let uniform_offset = buffers.uniforms.push(&GpuPickUniform {
            world_from_local: item.world_from_local,
            clip_from_world: submission.clip_from_world,
            tag: item.tag,
            sequence: submission.sequence,
            skin_base,
            pad: 0,
        });
        any_skinned |= item.skinned;
        draws.push(PickDraw {
            pipeline: pipeline_id,
            mesh: item.mesh,
            uniform_offset,
            skinned: item.skinned,
        });
    }
    if draws.is_empty() {
        // Nothing under the crop: push one dummy row so the uniform binding
        // (and thus the bind group) exists — the pass still needs to render
        // the sequence-carrying clear for the miss readback.
        buffers.uniforms.push(&GpuPickUniform {
            world_from_local: Mat4::IDENTITY,
            clip_from_world: Mat4::IDENTITY,
            tag: 0,
            sequence: submission.sequence,
            skin_base: 0,
            pad: 0,
        });
    }
    buffers
        .uniforms
        .write_buffer(&gpu.render_device, &gpu.render_queue);

    // The depth attachment, created once (the crop size is constant).
    if buffers.depth.is_none() {
        let texture = gpu.render_device.create_texture(&TextureDescriptor {
            label: Some("gpu_pick_depth"),
            size: Extent3d {
                width: CROP_SIZE,
                height: CROP_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        buffers.depth = Some(texture.create_view(&TextureViewDescriptor::default()));
    }

    // Even a draw-less submission (nothing under the cursor) must render the
    // clear, so the readback sees this sequence and resolves the miss.
    let Some(uniform_binding) = buffers.uniforms.binding() else {
        return;
    };
    let static_bind = gpu.render_device.create_bind_group(
        "gpu_pick_static_bind_group",
        &gpu.pipeline_cache
            .get_bind_group_layout(&pipeline.static_layout),
        &BindGroupEntries::sequential((uniform_binding.clone(),)),
    );
    let skinned_bind = any_skinned.then(|| {
        gpu.render_device.create_bind_group(
            "gpu_pick_skinned_bind_group",
            &gpu.pipeline_cache
                .get_bind_group_layout(&pipeline.skinned_layout),
            &BindGroupEntries::sequential((
                uniform_binding,
                gpu.skin_uniforms.current_buffer.as_entire_binding(),
            )),
        )
    });
    prepared.0 = Some(PreparedPickData {
        sequence: submission.sequence,
        draws,
        static_bind,
        skinned_bind,
    });
}

/// Encode the pick pass: clear the ID target to `(0, 0, sequence, 0)` and the
/// depth to the reverse-Z far plane, then draw every prepared candidate.
/// Scheduled late in `Core3d` (`PostProcess`), safely **after** the
/// GPU-avatar compute (which runs first, in `Prepass`) wrote this frame's
/// skin palettes. `Core3d` runs once per 3D view; the prepared data is
/// `take`n so the pass encodes exactly once per frame.
fn run_gpu_pick_pass(
    mut prepared: ResMut<PreparedGpuPick>,
    targets: Option<Res<GpuPickTargets>>,
    buffers: Res<GpuPickBuffers>,
    gpu: PickRenderWorld,
    mut ctx: RenderContext,
) {
    let Some(data) = prepared.0.take() else {
        return;
    };
    let Some(targets) = targets else {
        return;
    };
    let Some(id_view) = super::id_target_view(&targets, &gpu.gpu_images) else {
        return;
    };
    let Some(depth_view) = buffers.depth.as_ref() else {
        return;
    };

    // The clear color carries the sequence in the B channel, so even a pixel
    // no draw touches (a miss) correlates the readback to its submission.
    let clear = wgpu_types::Color {
        r: 0.0,
        g: 0.0,
        b: f64::from(data.sequence),
        a: 0.0,
    };
    let descriptor = RenderPassDescriptor {
        label: Some("gpu_pick_pass"),
        color_attachments: &[Some(RenderPassColorAttachment {
            view: id_view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(clear),
                store: StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(Operations {
                load: LoadOp::Clear(0.0),
                store: StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    };
    let mut pass = ctx.begin_tracked_render_pass(descriptor);
    for draw in &data.draws {
        // A still-compiling pipeline skips its draw (the pick resolves without
        // this candidate; the next request re-tries a compiled pipeline).
        let Some(pipeline) = gpu.pipeline_cache.get_render_pipeline(draw.pipeline) else {
            continue;
        };
        let Some(gpu_mesh) = gpu.meshes.get(draw.mesh) else {
            continue;
        };
        let Some(vertex_slice) = gpu.mesh_allocator.mesh_vertex_slice(&draw.mesh) else {
            continue;
        };
        let bind_group = if draw.skinned {
            match data.skinned_bind.as_ref() {
                Some(bind_group) => bind_group,
                None => continue,
            }
        } else {
            &data.static_bind
        };
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[draw.uniform_offset]);
        pass.set_vertex_buffer(0, vertex_slice.buffer.slice(..));
        match &gpu_mesh.buffer_info {
            RenderMeshBufferInfo::Indexed {
                count,
                index_format,
            } => {
                let Some(index_slice) = gpu.mesh_allocator.mesh_index_slice(&draw.mesh) else {
                    continue;
                };
                let Ok(base_vertex) = i32::try_from(vertex_slice.range.start) else {
                    continue;
                };
                let Some(end) = index_slice.range.start.checked_add(*count) else {
                    continue;
                };
                pass.set_index_buffer(index_slice.buffer.slice(..), *index_format);
                pass.draw_indexed(index_slice.range.start..end, base_vertex, 0..1);
            }
            RenderMeshBufferInfo::NonIndexed => {
                pass.draw(vertex_slice.range.clone(), 0..1);
            }
        }
    }
}

/// Register the render-world half onto the render sub-app.
pub(crate) fn build_render_app(render_app: &mut bevy::app::SubApp) {
    render_app
        .init_resource::<GpuPickSubmission>()
        .init_resource::<GpuPickWarmSet>()
        .init_resource::<PendingPickWarm>()
        .init_resource::<GpuPickBuffers>()
        .init_resource::<PreparedGpuPick>()
        .init_resource::<SpecializedMeshPipelines<GpuPickPipeline>>()
        .add_systems(RenderStartup, init_gpu_pick_pipeline)
        .add_systems(
            Render,
            (
                // Warming has no dependency on this frame's submission or the
                // skin-palette swap, but shares `SpecializedMeshPipelines`
                // with `prepare_gpu_pick`; either order is correct since both
                // only read/insert cache entries.
                warm_gpu_pick_pipelines,
                // After `PrepareResources` (Bevy's `prepare_skins` swap/upload),
                // so skinned candidates bind this frame's `current_buffer` — the
                // same ordering contract the GPU-avatar prepare uses.
                prepare_gpu_pick,
            )
                .in_set(RenderSystems::PrepareBindGroups),
        )
        .add_systems(
            Core3d,
            // Late in the pass stream: the GPU-avatar compute (Prepass set)
            // has already written this frame's palettes by the time the pick
            // pass samples them (§6.3).
            run_gpu_pick_pass.in_set(Core3dSystems::PostProcess),
        );
}

#[cfg(test)]
mod tests {
    use super::{GpuPickKey, GpuPickPipeline};
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Mesh, MeshVertexBufferLayouts, PrimitiveTopology};
    use bevy::render::render_resource::{
        CompareFunction, RenderPipelineDescriptor, SpecializedMeshPipeline as _, TextureFormat,
    };
    use pretty_assertions::assert_eq;

    /// The boxed error the tests report through.
    type TestError = Box<dyn core::error::Error>;

    /// Specialize the pick pipeline for `key` over a one-triangle mesh, skinned
    /// (with joint indices and weights) or position-only.
    fn specialize(skinned_mesh: bool, key: GpuPickKey) -> Result<RenderPipelineDescriptor, String> {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32, 0.0, 0.0]; 3]);
        if skinned_mesh {
            mesh = mesh
                .with_inserted_attribute(
                    Mesh::ATTRIBUTE_JOINT_INDEX,
                    bevy::mesh::VertexAttributeValues::Uint16x4(vec![[0, 0, 0, 0]; 3]),
                )
                .with_inserted_attribute(
                    Mesh::ATTRIBUTE_JOINT_WEIGHT,
                    vec![[1.0_f32, 0.0, 0.0, 0.0]; 3],
                );
        }
        let layout = mesh.get_mesh_vertex_buffer_layout(&mut MeshVertexBufferLayouts::default());
        GpuPickPipeline::new()
            .specialize(key, &layout)
            .map_err(|error| error.to_string())
    }

    /// The pick pass's render state, which nothing on screen would reveal if it
    /// changed: the depth test keeps the **nearest** surface under reverse-Z
    /// (`GreaterEqual`; a `Less` would pick the farthest, silently), nothing is
    /// culled (clothing and prim interiors pick from both sides), and the one
    /// target is the `Rgba32Uint` the readback decodes 16 bytes a texel of.
    #[test]
    fn the_pick_pipelines_keep_the_nearest_surface_from_both_sides() -> Result<(), TestError> {
        for (skinned, label) in [(false, "static"), (true, "skinned")] {
            let descriptor = specialize(skinned, GpuPickKey { skinned })?;
            let depth = descriptor
                .depth_stencil
                .as_ref()
                .ok_or("the pick pass tests depth")?;
            assert_eq!(
                depth.depth_compare,
                Some(CompareFunction::GreaterEqual),
                "{label}"
            );
            assert_eq!(depth.depth_write_enabled, Some(true), "{label}");
            assert_eq!(depth.format, TextureFormat::Depth32Float, "{label}");
            assert_eq!(descriptor.primitive.cull_mode, None, "{label}");
            let fragment = descriptor.fragment.as_ref().ok_or("the pick pass shades")?;
            let formats: Vec<Option<TextureFormat>> = fragment
                .targets
                .iter()
                .map(|target| target.as_ref().map(|target| target.format))
                .collect();
            assert_eq!(formats, vec![Some(TextureFormat::Rgba32Uint)], "{label}");
            assert!(
                fragment
                    .targets
                    .iter()
                    .flatten()
                    .all(|target| target.blend.is_none())
            );
        }
        assert_eq!(
            TextureFormat::Rgba32Uint.block_copy_size(None),
            u32::try_from(super::super::ID_TEXEL_BYTES).ok(),
            "the readback's texel stride is the target format's"
        );
        Ok(())
    }

    /// The skinned variant reads joint indices and weights, so a mesh without
    /// them is refused rather than drawn unskinned; with them it takes the
    /// `SKINNED` path and the skinned bind-group layout.
    #[test]
    fn the_skinned_pick_needs_a_skinned_mesh() -> Result<(), TestError> {
        assert!(
            specialize(false, GpuPickKey { skinned: true }).is_err(),
            "a position-only layout cannot feed the skinned variant"
        );
        let skinned = specialize(true, GpuPickKey { skinned: true })?;
        assert!(
            skinned
                .vertex
                .shader_defs
                .iter()
                .any(|def| format!("{def:?}").contains("SKINNED"))
        );
        assert_eq!(
            skinned
                .vertex
                .buffers
                .iter()
                .map(|buffer| buffer.attributes.len())
                .sum::<usize>(),
            3
        );
        let static_pick = specialize(true, GpuPickKey { skinned: false })?;
        assert!(
            static_pick.vertex.shader_defs.is_empty(),
            "the static variant ignores the joints"
        );
        assert_eq!(
            static_pick
                .vertex
                .buffers
                .iter()
                .map(|buffer| buffer.attributes.len())
                .sum::<usize>(),
            1
        );
        Ok(())
    }
}
