---
id: viewer-perf-unconsumed-vertex-attributes
title: One pipeline feeds vertex attributes 2 and 3 its vertex shader never reads
topic: viewer
status: ready
origin: the Vulkan validation layer's PERFORMANCE advice (2026-11-29)
refs: [viewer-perf-render-app-bound-frame]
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
