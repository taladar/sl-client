// The RLVa vision sphere (`@setsphere`): one pass of one sphere effect over the
// finished world frame — a port of the reference's `rlvF.glsl`.
//
// Each pixel's world position is rebuilt from the main-pass depth and measured
// against the sphere's origin; that distance picks how strongly the effect
// applies there (`effectStrength`), and the mode decides what it does: blend
// towards a colour, blur, shift red and blue apart, or pixelate.
//
// The reference runs this after its tone mapper and gamma, on a display-encoded
// buffer, so every mix, blur tap and colour it takes is in sRGB terms. This
// frame is display-referred but stored linear (the window's sRGB surface
// encodes it), so the pass encodes what it samples, works as the reference does
// and decodes what it writes. A blend colour of 0.5 is then the same mid grey
// it is there.
//
// The reference's texture coordinates start at the bottom of the screen and
// these start at the top, so the two operations that are not symmetric
// vertically — where pixelation blocks begin and which way a chromatic drift
// points — are mirrored to land where the reference puts them.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct RlvSpherePass {
    // World-from-clip, to rebuild a pixel's world position from its depth.
    world_from_clip: mat4x4<f32>,
    // The sphere's origin, world space (xyz).
    origin: vec4<f32>,
    // The camera's world position (xyz), for a pixel nothing was drawn at.
    camera: vec4<f32>,
    // `valuemin`, `distmin`, `valuemax`, `distmax` (`rlvEffectParam2`).
    ramp: vec4<f32>,
    // The mode's parameters (`rlvEffectParam4`).
    params: vec4<f32>,
    // Keep `valuemin` below `distmin` (x) and `valuemax` beyond `distmax` (y),
    // as 0 or 1 (`rlvEffectParam3`).
    extend: vec2<f32>,
    // The blur direction of this pass, in pixels (`rlvEffectParam5`).
    blur_direction: vec2<f32>,
    // The frame's size in pixels (`screen_res`).
    screen_res: vec2<f32>,
    // `ESphereMode` (`rlvEffectMode`).
    mode: u32,
    // The camera's far clip, metres: how far a pixel nothing was drawn at is.
    far_plane: f32,
};

@group(0) @binding(0) var<uniform> sphere: RlvSpherePass;
@group(0) @binding(1) var source_texture: texture_2d<f32>;
@group(0) @binding(2) var source_sampler: sampler;
@group(0) @binding(3) var depth_texture: texture_depth_multisampled_2d;

const PI: f32 = 3.14159265;

// The standard sRGB transfer, per channel.
fn linear_to_srgb(linear: vec3<f32>) -> vec3<f32> {
    let low = linear * 12.92;
    let high = 1.055 * pow(max(linear, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, linear <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(srgb: vec3<f32>) -> vec3<f32> {
    let low = srgb / 12.92;
    let high = pow((max(srgb, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, srgb <= vec3<f32>(0.04045));
}

// The frame at `uv`, display-encoded.
fn fetch(uv: vec2<f32>) -> vec3<f32> {
    return linear_to_srgb(textureSampleLevel(source_texture, source_sampler, uv, 0.0).rgb);
}

// `blur13`: a fixed 13-tap Gaussian along `direction` (pixels).
fn blur13(uv: vec2<f32>, direction: vec2<f32>) -> vec3<f32> {
    let off1 = vec2<f32>(1.411764705882353) * direction / sphere.screen_res;
    let off2 = vec2<f32>(3.2941176470588234) * direction / sphere.screen_res;
    let off3 = vec2<f32>(5.176470588235294) * direction / sphere.screen_res;
    var color = fetch(uv) * 0.1964825501511404;
    color += fetch(uv + off1) * 0.2969069646728344;
    color += fetch(uv - off1) * 0.2969069646728344;
    color += fetch(uv + off2) * 0.09447039785044732;
    color += fetch(uv - off2) * 0.09447039785044732;
    color += fetch(uv + off3) * 0.010381362401148057;
    color += fetch(uv - off3) * 0.010381362401148057;
    return color;
}

// `blurVariable`: a Gaussian of `kernel_size` taps and spread `strength`,
// with the incremental coefficients of GPU Gems 3 (pp. 877–889).
fn blur_variable(uv: vec2<f32>, kernel_size: f32, direction: vec2<f32>, strength: f32) -> vec3<f32> {
    let per_side = kernel_size / 2.0;
    var gaussian: vec3<f32>;
    gaussian.x = 1.0 / (sqrt(2.0 * PI) * strength);
    gaussian.y = exp(-0.5 / (strength * strength));
    gaussian.z = gaussian.y * gaussian.y;

    var sum = fetch(uv) * gaussian.x;
    var weight = gaussian.x;
    gaussian = vec3<f32>(gaussian.xy * gaussian.yz, gaussian.z);
    var i = 1.0;
    loop {
        if (i > per_side) {
            break;
        }
        sum += fetch(uv - i * direction / sphere.screen_res) * gaussian.x;
        sum += fetch(uv + i * direction / sphere.screen_res) * gaussian.x;
        weight += 2.0 * gaussian.x;
        gaussian = vec3<f32>(gaussian.xy * gaussian.yz, gaussian.z);
        i += 1.0;
    }
    return sum / weight;
}

// `chromaticAberration`: red and blue sampled `red_drift` / `blue_drift`
// pixels away, mixed in by `strength`.
fn chromatic_aberration(uv: vec2<f32>, red_drift: vec2<f32>, blue_drift: vec2<f32>, strength: f32) -> vec3<f32> {
    let source = fetch(uv);
    // The reference's drifts point up for a positive y; ours run down.
    let flip = vec2<f32>(1.0, -1.0);
    let drift = vec3<f32>(
        fetch(uv + red_drift * flip / sphere.screen_res).r,
        source.g,
        fetch(uv + blue_drift * flip / sphere.screen_res).b,
    );
    return mix(source, drift, strength);
}

// The point the view ray through `ndc_xy` reaches at the far clip.
fn far_point(ndc_xy: vec2<f32>) -> vec3<f32> {
    let mid = sphere.world_from_clip * vec4<f32>(ndc_xy, 0.5, 1.0);
    let dir = normalize(mid.xyz / mid.w - sphere.camera.xyz);
    return sphere.camera.xyz + dir * sphere.far_plane;
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let coord = vec2<i32>(in.position.xy);
    let depth = textureLoad(depth_texture, coord, 0);
    let ndc_xy = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    // Where this pixel's geometry is. Nothing drawn (reverse-Z depth 0) is the
    // far clip, as the reference's depth of one is.
    var world_pos: vec3<f32>;
    if (depth <= 0.0) {
        world_pos = far_point(ndc_xy);
    } else {
        let world_h = sphere.world_from_clip * vec4<f32>(ndc_xy, depth, 1.0);
        world_pos = world_h.xyz / world_h.w;
    }
    let distance = length(world_pos - sphere.origin.xyz);

    let value_min = sphere.ramp.x;
    let dist_min = sphere.ramp.y;
    let value_max = sphere.ramp.z;
    let dist_max = sphere.ramp.w;
    var strength = value_min + mix(0.0, value_max - value_min, (distance - dist_min) / (dist_max - dist_min));
    if (distance < dist_min) {
        strength = select(0.0, value_min, sphere.extend.x > 0.5);
    }
    if (distance > dist_max) {
        strength = select(0.0, value_max, sphere.extend.y > 0.5);
    }

    let alpha = textureSampleLevel(source_texture, source_sampler, uv, 0.0).a;
    var color: vec3<f32>;
    switch sphere.mode {
        case 0u: {
            color = mix(fetch(uv), sphere.params.rgb, strength);
        }
        case 1u: {
            color = blur13(uv, sphere.blur_direction * strength);
        }
        case 2u: {
            color = fetch(uv);
            if (strength > 0.0) {
                color = blur_variable(uv, sphere.params.x, sphere.blur_direction, strength);
            }
        }
        case 3u: {
            color = chromatic_aberration(uv, sphere.params.xy, sphere.params.zw, strength);
        }
        case 4u: {
            let on = sign(strength);
            let pixel = vec2<f32>(
                max(1.0, round(sphere.params.x * on)),
                max(1.0, round(sphere.params.y * on)),
            ) / sphere.screen_res;
            // Blocks start at the bottom edge, as the reference's coordinates do.
            let from_bottom = vec2<f32>(uv.x, 1.0 - uv.y);
            let snapped = pixel * floor(from_bottom / pixel);
            color = fetch(vec2<f32>(snapped.x, 1.0 - snapped.y));
        }
        default: {
            color = fetch(uv);
        }
    }
    // The frame's alpha is the glow mask, not coverage, so it passes through.
    return vec4<f32>(srgb_to_linear(color), alpha);
}
