// The GPU pick pass (roadmap/context/gpu-avatars.md §6): draw each candidate
// mesh into the cursor-cropped Rgba32Uint ID target, writing
// (tag, depth bits, sequence, 0) per fragment over a Depth32Float test —
// nearest-wins exactly like the visible pass.
//
// Two variants share this module: the static one places vertices by the
// entity's `world_from_local` and then the cropped `clip_from_world`, world
// position first as Bevy's mesh pipeline does — so a vertex two meshes share
// (a terrain patch seam) lands at one clip position from both and the pick
// is as watertight as the visible pass; the SKINNED one reproduces Bevy's
// skinning by blending the palette matrices out of the very
// `SkinUniforms.current_buffer` the visible pass consumes (world-space
// `joint_world * inverse_bind` rows, weights used raw exactly as rendered),
// so a GPU-posed avatar is picked where it is drawn.

/// The per-draw parameters (a dynamic-offset uniform row per candidate).
struct PickUniform {
    /// Static: the entity's world transform. Skinned: unused (the palette
    /// supplies it).
    world_from_local: mat4x4<f32>,
    /// The cropped clip_from_world, shared by every draw of a submission.
    clip_from_world: mat4x4<f32>,
    /// The encoded pick tag (class:4 | index:28).
    tag: u32,
    /// The submission sequence, for readback correlation.
    sequence: u32,
    /// Skinned only: this entity's first palette row in the skin buffer.
    skin_base: u32,
    /// Padding.
    _pad: u32,
}

@group(0) @binding(0) var<uniform> pick: PickUniform;

/// Bevy's live skin palette buffer (`SkinUniforms.current_buffer`).
@if(SKINNED)
@group(0) @binding(1) var<storage, read> pick_joints: array<mat4x4<f32>>;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @if(SKINNED)
    @location(1) joint_indices: vec4<u32>,
    @if(SKINNED)
    @location(2) joint_weights: vec4<f32>,
}

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
}

@vertex
fn vertex(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    // Bevy's skin_model: the weighted palette sum replaces the model matrix.
    @if(SKINNED)
    let model = in.joint_weights.x * pick_joints[pick.skin_base + in.joint_indices.x]
        + in.joint_weights.y * pick_joints[pick.skin_base + in.joint_indices.y]
        + in.joint_weights.z * pick_joints[pick.skin_base + in.joint_indices.z]
        + in.joint_weights.w * pick_joints[pick.skin_base + in.joint_indices.w];
    @if(SKINNED)
    out.clip_position = pick.clip_from_world * (model * vec4<f32>(in.position, 1.0));
    @if(!SKINNED)
    out.clip_position = pick.clip_from_world * (pick.world_from_local * vec4<f32>(in.position, 1.0));
    return out;
}

@fragment
fn fragment(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<u32> {
    // The fragment's own depth rides the G channel, so a single readback
    // carries hit identity and hit depth for the surviving (nearest) fragment.
    return vec4<u32>(pick.tag, bitcast<u32>(frag.z), pick.sequence, 0u);
}
