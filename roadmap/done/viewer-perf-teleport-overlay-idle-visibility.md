---
id: viewer-perf-teleport-overlay-idle-visibility
title: Teleport progress overlay writes Hidden visibility every idle frame
topic: viewer
status: done
origin: per-frame ECS churn audit (2026-08-09)
refs: [viewer-perf-minimap-compass-visibility-writes]
---

Context: [context/viewer.md](../context/viewer.md).

`render_overlay` (`sl-viewer-places/src/teleport_progress.rs`, Update,
no run condition) writes `*visibility = Visibility::Hidden` on `OverlayRoot`
**unconditionally every frame** in the idle case (`flow.entry == None`, the
overwhelmingly common state; still so at the 2026-10-15 audit). The overlay's
buttons/text are already equality-gated; the in-flight title colour write is
unconditional but transient.

Fix: `set_if_neq` the idle visibility write (and the title colour while at
it). Optionally add a run condition so the whole system skips when no
teleport is in flight and the overlay is already hidden — see
[[viewer-perf-run-condition-gating]] for the idiom.

## Done (2026-12-05)

`render_overlay` now writes every visibility it owns (the root, the message
line and the buttons) through a local `set_shown` that uses `set_if_neq`, so an
idle frame leaves `OverlayRoot`'s `Visibility` untouched. The message line had
the same unconditional write on every in-flight frame and is guarded too.

The title colour needed nothing: it has since become the `TITLE_SUCCESS_CLASS` /
`TITLE_FAILED_CLASS` state classes, set through the already guarded
`set_state_class`.

No run condition was added. With the writes guarded, the idle run is one
resource read and one query lookup. A condition would also have to keep the
system running for the success auto-hide and the elapsed-time detail line,
which would make it a second copy of the flow logic for no measurable gain.

`an_idle_overlay_leaves_its_visibility_unchanged` finds no `Changed<Visibility>`
on idle frames, exactly two changes when a teleport starts (the root and
Cancel), one when it ends and none on the quiet frames in between. It fails on
the first idle frame when the old unconditional write is put back.
