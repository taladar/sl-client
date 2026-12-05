---
id: viewer-naga-spirv-fails-spirv-val
title: naga's SPIR-V fails spirv-val (VUID-StandaloneSpirv-None-10684), and wgpu hides it
topic: viewer
status: bugs
origin: viewer-perf-unconsumed-vertex-attributes, a release run of the validation e2e test (2026-12-05)
refs: [viewer-perf-unconsumed-vertex-attributes]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

The e2e test `the_catalogue_scene_passes_the_vulkan_validation_layer` (module
`validation`), built with `--cargo-profile release`, ran a viewer whose log
held ten reports of the Khronos validation layer, all one error:

```text
Validation Error: [ VUID-StandaloneSpirv-None-10684 ] | MessageID = 0xb210f7c2
vkCreateShaderModule(): pCreateInfo->pCode (spirv-val produced an error):
Invalid explicit layout decorations on type '10[%10]', the Function storage
class has an explicit layout from the Offset decoration
  %413 = OpVariable %_ptr_Function__struct_10 Function %415
```

A Function-storage variable whose struct type carries `Offset` decorations.
SPIR-V 1.4 and earlier allow that on Function and Private variables, but later
versions do not, and naga writes SPIR-V 1.5 and later for us.

## Cause: a known naga bug that wgpu suppresses

This is <https://github.com/gfx-rs/wgpu/issues/7696> (open; reported against
naga 30.0.1 and 30.0.2 as well). naga's SPIR-V back end shares one decorated
type between buffer-backed and function-local uses, for structs, arrays (with
`ArrayStride`) and Private variables alike.

wgpu-hal's debug-utils messenger callback drops this message ID on purpose
(`wgpu-hal/src/vulkan/instance.rs`, "Silence Vulkan Validation error
VUID-StandaloneSpirv-None-10684 … This is a bug. To prevent massive noise in
the tests, lets suppress it for now."). So it only shows when the layer reports
without that messenger. That happens when `InstanceFlags::DEBUG` is off, as in
a release build given only `WGPU_VALIDATION=1`, and the layer then prints to
stdout itself. The SPIR-V is the same either way. naga's
`WriterFlags::DEBUG` adds only names and source strings. Every build ships
it, and drivers accept it today.

The validation stage now sets `WGPU_DEBUG=1`, so its reports go through the
messenger and this error is filtered there, as in every wgpu application.

## What to do

- Watch #7696. When naga fixes it, our wgpu fork picks it up on the next
  rebase. The suppression then goes as well (the issue asks for
  `24752af93a5706bf89d2fdd78f32fe46de6cf4b1` to be reverted).
- Or fix it in naga's `src/back/spv` in the wgpu fork and submit it upstream
  (`sl-client-fork-upstream-for-upstream-bugs`). That means emitting an
  undecorated twin of each type that a Function or Private variable uses, and
  it touches every load and store between the two.

## Upstream fixes in review (checked 2026-12-05)

Three open wgpu PRs address it, so a fix of our own would duplicate them:
<https://github.com/gfx-rs/wgpu/pull/11173> (implicit-layout types for
Workgroup, TaskPayload, Private and Function, `OpCopyLogical` in spv-in, and
the suppression re-enabled), <https://github.com/gfx-rs/wgpu/pull/11034>
(explicit layout decorations only on buffer types) and
<https://github.com/gfx-rs/wgpu/pull/9295> (Workgroup only). Pick up whichever
lands on the next fork rebase.
