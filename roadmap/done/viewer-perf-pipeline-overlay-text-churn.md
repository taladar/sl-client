---
id: viewer-perf-pipeline-overlay-text-churn
title: Pipeline debug overlay rewrites its Text unconditionally every frame
topic: viewer
status: done
origin: per-frame ECS churn audit (2026-08-09)
refs: [viewer-perf-ui-layout-gate-open-widget-churn]
---

Context: [context/viewer.md](../context/viewer.md).

`update_pipeline_overlay` (now `sl-viewer-world-scene/src/diagnostics.rs`,
Update, every frame with no run condition) does
`*text = Text::new(format_pipeline(…))` unconditionally each frame while the
overlay is toggled on (still so at the 2026-10-15 audit) — no equality check,
and the node is not `FixedSlotContentSize`. The resulting `ContentSize` churn
trips `ui_perf::ui_layout_dirty` → full relayout + parley reshape every frame
the panel is visible. Off by default (key-toggled `PipelineOverlayVisible`), so
it only bites a developer with the overlay open — but that is exactly when frame
times are being read, skewing the measurement.

Fix: equality-guard the text write (the string rarely changes), mark the node
`FixedSlotContentSize` with a content-independent width per the
`status_bar.rs:502-565` pattern, and/or `run_if` on `PipelineOverlayVisible`.
The visibility writes in the same system are already equality-gated.

## Resolution

All three remedies, the `run_if` having been in place already
(`pipeline_overlay_active`, since the audit):

- **Equality guard.** The text is written with `set_if_neq`, so a frame whose
  figures match the last ones marks nothing changed.
- **Fixed slot.** The text node carries `FixedSlotContentSize` and sits in a
  new `PipelineStatusPanel` box: absolute, stretched from the old corner insets
  to the root's right and bottom edges, clipping overflow. The box's size does
  not depend on the text, so a counter ticking during a load no longer trips
  `ui_layout_dirty`. It is stretched rather than given a pixel size so a skin
  that enlarges the overlay font is not clipped by a guess at the panel's size.
  The text never wraps (`TextLayout::no_wrap`), since between relayouts its
  glyphs are laid out against a stale width; a longer line runs on to the right
  instead of breaking. The panel is multi-line, unlike the status-bar
  read-outs, but its line count is fixed and the box absorbs its height too.
- **Click-through.** Both nodes are `Pickable::IGNORE`; the box covers most of
  the window while the panel is shown, and would otherwise block world clicks.

Found on the way: `setup_pipeline_overlay` found the UI root with
`Query<Entity, With<UiRoot>>`, but `UiRoot` is a resource, and in Bevy 0.20 a
resource sits on an entity of its own, so the panel was parented to that entity
rather than to the styled root its comment said it needed. It now reads
`Res<UiRoot>`. The same filter in `sl-viewer-ui-sounds` is filed as
[[viewer-skin-ui-sounds-never-read]].

A unit test checks the spawned structure (parent, hidden box pinned to the
root's edges and clipping, fixed-slot unwrapped text, both click-through). A
fake-grid capture with `SL_VIEWER_PIPELINE_OVERLAY=1 --capture-ui` shows all
twelve lines whole, unwrapped, with live counts.
