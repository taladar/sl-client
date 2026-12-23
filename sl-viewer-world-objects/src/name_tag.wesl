// World-space name-tag billboard shader (the reference viewer's `LLHUDNameTag`
// rendering, `llhudnametag.cpp::renderText`): one mesh per tag, authored in
// tag-local **physical pixels ÷ 1024** around the bubble centre, expanded here
// into a camera-facing quad fan whose on-screen size stays constant at every
// distance — the reference's "pixel vector" behaviour
// (`LLViewerCamera::getPixelVectors`).
//
// Per-frame data reaches the shader without touching the material asset (which
// would recreate its bind group every frame):
// - the anchor's world position rides the entity transform (mesh uniform);
// - the anti-overlap screen offset and the tag's own opacity ride the
//   per-instance `MeshTag` u32 (two offset-biased 12-bit pixel components,
//   billboard-local, +y up, in bits 20-31 and 8-19; the opacity byte, which
//   fades a tag shown briefly, in bits 0-7);
// - the distance fade is computed here from the view position, so tags fade
//   with range (`alpha = 1 − (dist − fade_start) / fade_range`, the reference's
//   `mFadeDistance`/`mFadeRange`) with zero CPU writes.
//
// Vertex channels:
// - `position.xy`: tag-local pixels ÷ 1024 (bubble-centred, +y up);
// - `position.z`: the camera-pull distance in metres (the reference pushes a
//   tag toward the camera by the source object's radius so the avatar's own
//   head does not swallow it);
// - `uv0`: atlas UV for glyph quads; **negative sentinel** on bubble vertices,
//   carrying `(−half_w, −half_h)` of the bubble in pixels (constant across the
//   quad, so the fragment recovers the SDF half-extents as `−uv0`);
// - `uv1`: bubble vertices carry the corner's signed offset from the bubble
//   centre in pixels (interpolating to the fragment's local position — the
//   rounded-rect SDF sample point); glyph vertices carry `(0, 0)`;
// - `color`: linear premultiplied-nothing straight RGBA — the bubble tint, the
//   drop-shadow black, or the glyph line colour (white for colour emoji);
// - `frame`: the whole tag's half width and the height of its top above the
//   anchor, physical pixels — the same on every vertex of a tag. A pinned tag
//   (a chat bubble, `params.z` = 1) is kept whole on screen with it.
//
// A pinned tag is placed in screen space rather than on a world billboard
// (`LLHUDNameTag::updateScreenPos` with `mVisibleOffScreen`): an anchor out of
// view — beside, above or behind the camera — is projected onto the screen's
// edge along the line from the centre (`projectPosAgentToScreenEdge`), and the
// tag is clamped so all of it stays inside the viewport. On screen that is the
// same picture as the billboard, whose size is constant in pixels anyway.

import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings as view_bindings,
};

// Material params: x = fade-start distance (m), y = fade range (m), z = 1 to
// pin the tag to the screen's edge while its anchor is out of view, w = unused
// (the reference's +25 px screen lift is baked into the mesh, where the layout
// scale factor is known).
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: vec4<f32>;
// The glyph-atlas page this tag mesh (or page mesh) samples.
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var atlas_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var atlas_sampler: sampler;

// One tag vertex (see the channel table in the header comment).
struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) uv0: vec2<f32>,
    @location(2) uv1: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) frame: vec2<f32>,
}

// Interpolated fragment inputs: the atlas UV (or bubble sentinel), the bubble
// SDF sample point, the authored colour, and the camera→anchor distance the
// distance fade needs.
struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv0: vec2<f32>,
    @location(1) uv1: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) anchor_dist: f32,
    // The tag's own opacity from its mesh tag (constant across the tag).
    @location(4) tag_alpha: f32,
}

// Tag-local pixel coordinates are stored ÷ 1024 so the mesh AABB stays tiny and
// the Transparent3d sort key (the transformed AABB centre) stays on the anchor.
const UNITS_TO_PIXELS: f32 = 1024.0;

// The bias added to each signed 12-bit `MeshTag` offset component.
const TAG_OFFSET_BIAS: f32 = 2048.0;

// The minimum distance, metres, the pulled billboard is kept from the camera, so
// the camera-pull never drags it behind the near plane (Bevy's default near is
// 0.1 m) — a fixed margin standing in for the reference's `near + 0.1` clamp.
const MIN_CAMERA_DIST: f32 = 0.2;

@vertex
fn vertex(in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    // The entity translation IS the anchor (the mesh is bubble-centred).
    let anchor = world_from_local[3].xyz;
    let camera = view_bindings::view.world_position;
    let anchor_dist = distance(anchor, camera);

    // Pull the billboard origin toward the camera by the baked radius so the
    // source object's own body cannot occlude its text, clamping so the pulled
    // point stays comfortably in front of the near plane. A large pull (a big
    // object's floating text) would otherwise yank the billboard behind the near
    // clip and vanish as the camera approaches — the reference clamps the push
    // to `near + 0.1` (`llhudtext.cpp` `updateVisibility`); `MIN_CAMERA_DIST` is
    // that guard, a fixed margin beyond Bevy's default 0.1 m near plane.
    let pull = min(in.position.z, max(anchor_dist - MIN_CAMERA_DIST, 0.0));
    let to_camera = select(
        vec3<f32>(0.0, 0.0, 0.0),
        (camera - anchor) / max(anchor_dist, 0.001),
        anchor_dist > 0.001,
    );
    let pulled = anchor + to_camera * pull;

    // Metres per physical pixel at the pulled point's view depth: the vertical
    // NDC range (2) spans `viewport.h` pixels scaled by the projection's
    // `f = clip_from_view[1][1]` (the main camera is always perspective).
    let view_pos = view_bindings::view.view_from_world * vec4<f32>(pulled, 1.0);
    let depth = max(-view_pos.z, 0.05);
    let metres_per_pixel =
        2.0 * depth / (view_bindings::view.viewport.w * view_bindings::view.clip_from_view[1][1]);

    // Billboard basis: the view's world-space right/up columns.
    let right = view_bindings::view.world_from_view[0].xyz;
    let up = view_bindings::view.world_from_view[1].xyz;

    // Per-instance anti-overlap offset (billboard-local px, +y up), packed as
    // two offset-biased 12-bit fields in the mesh tag, above its opacity byte.
    let tag_bits = mesh_functions::get_tag(in.instance_index);
    let overlap_offset = vec2<f32>(
        f32(tag_bits >> 20u),
        f32((tag_bits >> 8u) & 0xfffu),
    ) - TAG_OFFSET_BIAS;
    out.tag_alpha = f32(tag_bits & 0xffu) / 255.0;

    let local_px = in.position.xy * UNITS_TO_PIXELS + overlap_offset;
    if params.z > 0.5 {
        out.clip_position = pinned_clip_position(pulled, local_px, in.frame);
    } else {
        let world = pulled + (right * local_px.x + up * local_px.y) * metres_per_pixel;
        out.clip_position = view_bindings::view.clip_from_world * vec4<f32>(world, 1.0);
    }
    out.uv0 = in.uv0;
    out.uv1 = in.uv1;
    out.color = in.color;
    out.anchor_dist = anchor_dist;
    return out;
}

// The depth a pinned tag whose anchor is behind the camera is drawn at: any
// value inside the reverse-Z range does, as the tag tests against no depth.
const PINNED_BEHIND_DEPTH: f32 = 0.000001;

// The clip position of one vertex `local_px` (pixels from the anchor, +y up) of
// a pinned tag whose frame is `frame`, anchored at `anchor`: the anchor's
// screen point, pushed onto the screen's edge when it is out of view and then
// clamped so the whole tag stays inside the viewport.
fn pinned_clip_position(anchor: vec3<f32>, local_px: vec2<f32>, frame: vec2<f32>) -> vec4<f32> {
    let viewport = view_bindings::view.viewport.zw;
    let clip = view_bindings::view.clip_from_world * vec4<f32>(anchor, 1.0);
    let in_front = clip.w > 0.0;
    // Behind the camera, the reference mirrors the projection back, which is
    // dividing by the magnitude of `w` rather than by `w`.
    var ndc = clip.xy / max(abs(clip.w), 0.00001);
    let reach = max(abs(ndc.x), abs(ndc.y));
    if (!in_front || reach > 1.0) && reach > 0.0 {
        // The viewport is the square [-1, 1]² in NDC, so the edge point along
        // the line from the centre is the point scaled down to reach 1.
        ndc = ndc / reach;
    }
    var screen = (ndc * 0.5 + vec2<f32>(0.5, 0.5)) * viewport;
    screen.x = clamp(screen.x, frame.x, max(viewport.x - frame.x, frame.x));
    screen.y = clamp(screen.y, 0.0, max(viewport.y - frame.y, 0.0));
    let position = (screen + local_px) / viewport * 2.0 - vec2<f32>(1.0, 1.0);
    var depth = PINNED_BEHIND_DEPTH;
    if in_front {
        depth = clamp(clip.z / clip.w, PINNED_BEHIND_DEPTH, 1.0);
    }
    return vec4<f32>(position, depth, 1.0);
}

// The bubble's rounded-corner radius, in physical pixels (the reference uses a
// `Rounded_Rect` 9-slice; an SDF gives the same read with resolution-independent
// anti-aliased corners).
const CORNER_RADIUS_PX: f32 = 8.0;

// Signed distance to a rounded rectangle centred on the origin with half
// extents `b` and corner radius `r` (negative inside).
fn rounded_rect_sdf(point: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(point) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // The reference's distance fade: full inside `fade_start`, gone past
    // `fade_start + fade_range` (`llhudnametag.cpp` `mFadeDistance`/`mFadeRange`).
    let fade = clamp(
        1.0 - (in.anchor_dist - params.x) / max(params.y, 0.001),
        0.0,
        1.0,
    );

    var color: vec4<f32>;
    if in.uv0.x < 0.0 {
        // Bubble quad: rounded-rect SDF, half extents recovered from the
        // constant negative sentinel, sample point from the interpolated
        // corner offsets, ~1 px anti-aliased edge.
        let half_extents = -in.uv0;
        let d = rounded_rect_sdf(in.uv1, half_extents, CORNER_RADIUS_PX);
        let aa = max(fwidth(d), 0.001);
        let coverage = 1.0 - smoothstep(-aa, aa, d);
        color = vec4<f32>(in.color.rgb, in.color.a * coverage);
    } else {
        // Glyph (or drop-shadow) quad: atlas pages store white + alpha for
        // mask glyphs and full colour for emoji, so `sample × vertex colour`
        // is correct for both.
        let sampled = textureSample(atlas_texture, atlas_sampler, in.uv0);
        color = sampled * in.color;
    }
    color.a = color.a * fade * in.tag_alpha;
    if color.a <= 0.001 {
        discard;
    }
    return color;
}
