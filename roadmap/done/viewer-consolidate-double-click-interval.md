---
id: viewer-consolidate-double-click-interval
title: Consolidate the per-widget double-click interval constants
topic: viewer
status: done
origin: user request (2026-07-27), while adding the avatar-profile group list
refs: [viewer-social-groups, viewer-avatar-profile-group-list]
---

Context: [context/viewer.md](../context/viewer.md).

Many lists and surfaces have grown their **own** double-click-interval
constant (audited 2026-10-15) — mostly 0.4 s, but inventory already drifted to
0.35 s, which is exactly the inconsistency this task removes:

- `sl-viewer-people/src/groups.rs` `DOUBLE_CLICK_SECS` (People-pane groups).
- `sl-viewer-people/src/avatar_profile.rs` `GROUP_DOUBLE_CLICK_SECS` (the
  2nd-Life group list).
- `sl-viewer-people/src/people.rs` `DOUBLE_CLICK_SECS` (friends list).
- `sl-viewer-people/src/radar.rs` `DOUBLE_CLICK_SECS` (radar rows).
- `sl-viewer-places/src/top_objects.rs` `DOUBLE_CLICK_SECS` (top objects).
- `sl-viewer-edit/src/edit_contents.rs` `DOUBLE_CLICK_SECONDS` (contents tab).
- `sl-viewer-inventory/src/inventory.rs` and `inventory_gallery.rs`
  `DOUBLE_CLICK_SECS` (0.35 s).
- `sl-viewer-map/src/minimap.rs` `DOUBLE_CLICK_SECONDS` and
  `sl-viewer-map/src/world_map.rs` `WORLD_MAP_DOUBLE_CLICK_SECONDS` (plus a
  6 px slop constant each).
- `sl-client-bevy-viewer/src/double_click_teleport.rs` `DOUBLE_CLICK_SECONDS`
  (in-world double-click, also with a 6 px slop).

(`DOUBLE_TAP_RUN_WINDOW_SECS` in `sl-viewer-world-view/src/movement.rs` is the
double-tap-to-run key window, a different setting — leave it out.)

Replace them with a **single** source of truth: either one shared const in a
common UI module (e.g. `crate::ui`), or — better — a **preference** (user-facing
options belong in the preferences floater, not per-site consts), so the
double-click speed is tunable like a real viewer's. Wire every double-click site
to it.

## Done (2026-12-05)

The constants went first, with `viewer-double-click-window-frame-clock`
(commit `e85afb08`): every site listed above asks
`sl_viewer_ui_core::double_click::DoubleClickWindow`, which reads picking's
`PickingSettings::multi_click_interval`. This task added the rest:

- **A preference.** `DoubleClickInterval` (seconds, section `ui`, default 0.5,
  picking's own default) is a slider with a reset button under Preferences ▸
  General ▸ Interface. `apply_double_click_interval` writes it to the picking
  settings, clamped to 0.15–1.5 s. It writes only when the preference
  changes, not every time the picking settings differ, because a synthetic
  click pins the interval while it plays and then restores the old one. A
  change made during a pin waits until the pin ends
  (`SyntheticInput::pins_the_interval`), so the restore cannot undo it. The
  reference has no such preference because it uses the operating system's
  double-click time, and the windowing layer here does not expose that.
- **One travel limit.** The 6 px slop constants of the world, minimap and world
  map double clicks are now `DOUBLE_CLICK_SLOP_PX`, checked through
  `DoubleClickWindow::holds_at`. The world map's 4 px `CLICK_SLOP` (click
  versus drag) is a different limit and stays where it is.

Unit tests cover the applier: the untouched default, a live edit, clamping at
both ends, not overwriting another writer, and a change made during a
synthetic pin. They also cover `holds_at`.
