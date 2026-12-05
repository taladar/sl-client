---
id: viewer-perf-unconsumed-vertex-attributes
title: One pipeline feeds vertex attributes 2 and 3 its vertex shader never reads
topic: viewer
status: done
origin: the Vulkan validation layer's PERFORMANCE advice (2026-11-29)
refs: [viewer-perf-render-app-bound-frame, viewer-naga-spirv-fails-spirv-val]
---

Context: [context/viewer.md](../context/viewer.md).

The e2e test the_catalogue_scene_passes_the_vulkan_validation_layer (module
`validation`) logs the layer's `WARNING-Shader-OutputNotConsumed` for one
graphics pipeline: its vertex input state supplies locations 2 and 3 and the
vertex shader reads neither. It costs some vertex fetch, likely little. The
shader module carries no debug name, so the first step is naming it: run a
viewer with `WGPU_VALIDATION=1` and the pipeline labels in the layer's
`objects:` line, or bisect by material. Then drop the attributes from that
pipeline's layout (a custom material's `specialize`, or a prepass variant).

## Resolution (2026-12-05)

It was the terrain's **shadow** pipeline. Bevy also runs a material's
`specialize` on its prepass pipelines (`PrepassPipelineSpecializer` calls the
material's `user_specialize`), and the shadow casters' depth pass is one.
`TerrainMaterial::specialize` replaced that pipeline's vertex buffers with the
terrain shader's own layout: position, normal, UV0 and blend weights at 0 to 3.
Bevy's prepass vertex shader reads position at 0 and UV0 at 1, so it took the
normal for its UV and left 2 and 3 unread. Under a normal prepass it would also
have read the blend weights as the normal. No camera uses one today. The layout
is now pinned only on a pipeline whose vertex shader is the terrain's
(`pin_terrain_vertex_layout` in `sl-client-bevy/src/terrain.rs`), and a unit
test checks both cases. No other custom material does this: the others either
match Bevy's prepass locations, or are additive or opt out of prepass and
shadows.

The shader module still had no name. Confirmation came from the fix itself: a
release run of the validation test now logs no report at all.

### The test could not fail in a release build

Running the test with `--cargo-profile release` showed the stage had been
blind there. `WGPU_VALIDATION=1` alone sets wgpu's `InstanceFlags::VALIDATION`
but not `DEBUG`, and only `DEBUG` installs the debug-utils messenger. The layer
then printed its own `Validation Error: [ … ]` reports to stdout, and the stage
only read `wgpu_hal::vulkan::instance` records, so ten errors went unseen and
the test passed. The stage now sets `WGPU_DEBUG=1` as well, and reads the
layer's own stdout form as a backstop (`native_layer_report`, unit-tested).
All ten errors were `VUID-StandaloneSpirv-None-10684`. That is a known naga bug
(gfx-rs/wgpu#7696), present in every build, which wgpu-hal's messenger
callback suppresses on purpose. The messenger is absent without `DEBUG`, which
is why those ten errors reached stdout. Tracked in
[[viewer-naga-spirv-fails-spirv-val]].
