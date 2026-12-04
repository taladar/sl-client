---
id: viewer-audit-extract-and-test-pure-logic
title: Extract the pure logic trapped inside viewer systems and test it
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 8
refs: [viewer-audit-collider-settle-treadmill]
---

Context: [context/viewer.md](../context/viewer.md).

A collection of small, high-value extractions. Each is plain data in, plain data
out, currently zero-coverage, and several would have caught a bug in this audit.

**Physics and camera** (`sl-viewer-world-view`):

- `collider_needs_build(existing, scale, non_solid, shape) -> bool` and
  `collider_job_settled(mesh, physics_available, points_empty) -> (bool, bool)`
  from `physics.rs:2096-2158` — one assertion fails today, see
  [[viewer-audit-collider-settle-treadmill]];
- `collide_camera` (`camera.rs:1326`) is **already** a free function over
  `(&StaticRaycastIndex, &DynamicColliders, focus, eye, &HashSet<Entity>)` and
  has no test, despite governing the most user-visible camera bug class. Assert:
  no hit leaves the eye unchanged; a wall at `d` puts it at
  `d - COLLISION_PADDING`; **a focus inside a cuboid gives the far exit, not the
  origin** (the hollow-cast rationale the comment spends 12 lines on); the
  ignore-set excludes own-avatar colliders;
- `scroll_notches` (`camera.rs:386`) — assert a 20 px `Pixel`-unit scroll equals
  one `Line` notch, the platform-parity guarantee the constant exists for;
- `avatar_at_ground_floor` (`physics.rs:2424`), `clip_axis` (`:759`),
  `collider_extents` (`:456`);
- `gather_object_geometry` (`physics.rs:1512`) with a small ECS app: assert
  linkset children are excluded and holder scale is applied **exactly once** —
  the invariant a physical flexi or tree currently violates, because
  `refine_physical_colliders` (`:1600`) lacks the flexi/category guards its
  static twin has at `:2023`;
- `parent_local_point` (`gizmos.rs:2540`) and `parent_local_rotation` (`:2557`)
  are correct only by cancellation, relying on the ancestor chain carrying
  exactly one `sl_to_bevy_rotation` at the root. Nothing enforces it; one extra
  Bevy-only rotation between root and child silently corrupts every linked-part
  drag.

**Edit tools** (`sl-viewer-edit`): `clamp_corner_factor` (`gizmos.rs:2314` —
assert no object leaves `[MIN_PRIM_SCALE, MAX_PRIM_SCALE]` and that one
saturating object clamps the whole selection), `primary_face_fold` (`:2295`),
`off_line_distance` (`:2335`), `corner_scale_ticks` (`:689`),
`face_scale_ticks` (`:630`), and the three pure functions in
`edit_texture_align.rs`. `node_modifiable` / `node_movable`
(`edit_undo.rs:69`, `:77`) are tested only with `properties() == None`, so the
actual permission-mask decode is uncovered.

**Feature crates**: `InventoryFilter::passes` (`inventory_filters.rs`, 861 lines
/ 4 tests — the single most testable predicate in the group),
`Page::append_reply` (`search.rs:730`), `WorldMapTiles::{request,drain,state}`,
`tile_level` / `tile_corner`, the parcel-audio autoplay decision, `expiry_text`
/ `parcel_owner_label` / `day_cycle_summary` (`about_land.rs`, 3309 lines / 0
tests), `prettify` and the `wearable_permissions` to-text round-trip
(`edit_wearable.rs`).

**UI**: `apply_persisted_widths` / `encode_widths` (`ui_table.rs:1315`, `:1339`
— a string round-trip with clamping), `arrow_scroll_delta` (`ui_tab.rs:836`),
`rank_local_lights` extracted from `drive_local_lights`
(`sl-viewer-world-scene/src/lights.rs:264` — the existing tests cover only
`luminance` and `legacy_distance_attenuation`, not the ranking, the
zero-brightness skip, or the `MAX_LOCAL_LIGHTS` truncation), `menu.rs`'s
`navigable_rows` / `step_highlight`, and
`ScreenshotSchedule::step` extracted from `screenshot.rs:125-153`
(assert the first capture lands at exactly `start_delay`, `next_at` advances by
exactly `interval`, exactly `max_frames` captures, and `HoldForSaves` rather
than `Finish` while saves pend — plus that `ScreenshotSchedule::new` (`:74`)
rejects a non-numeric env value instead of dumping every frame).

**gpu_pick render invariants** (`gpu_pick/render.rs`, zero tests) — all
reachable through the pure `specialize(&self, key, layout)` (`:86`): assert
`Err` for `GpuPickKey { skinned: true }` over a POSITION-only layout;
`depth_compare == GreaterEqual` (`:134`, where a `Less` silently picks the
**farthest** surface with no visual tell); `cull_mode == None` (`:128`);
`targets[0].format == Rgba32Uint` (`:122`, which must match
`parse_centre_pixel`).

**The viewer binary's own pure functions**, all untested: `parse_sl_vec3`
(`lib.rs:686` — the SL-to-Bevy `(x,y,z)` to `(x,z,-y)` axis map, silently wrong
if the flip ever regresses), `grid_login_uri` (`:701`), `resolve_login_uri`
(`:717` — a four-level precedence ladder, duplicated verbatim in both REPL
binaries), `replay_camera_start` (`:2586`).

## Audit 2026-10-15

Line numbers above have drifted throughout. Already covered since the audit:

- the `collider_needs_build` / `collider_job_settled` bullet is moot —
  [[viewer-audit-collider-settle-treadmill]] is done and those helpers no
  longer exist under those names;
- `collide_camera` (now `camera.rs:1819`, with a clearance argument) has
  `collision_leaves_the_framed_sphere_clear`;
- `tile_level` / `tile_corner` moved to the pure
  `sl-viewer-map/src/world_map_math.rs` and are tested there;
- `apply_persisted_widths` / `encode_widths` have
  `widths_round_trip_and_clamp` and `malformed_widths_are_dropped_part_by_part`
  in `ui_table.rs`;
- the gizmo drag planning partly moved to `sl-viewer-edit/src/gizmos/plan.rs`
  (which calls `clamp_corner_factor` / `primary_face_fold`), still untested.

Everything else listed is still untested (e.g. `scroll_notches`,
`ScreenshotSchedule`'s cadence — its tests cover only the sky report —,
`gpu_pick/render.rs` with zero tests, `InventoryFilter::passes` at 4 tests,
`parse_sl_vec3` / `resolve_login_uri` now at `lib.rs:816` / `:850`, and the
local-light ranking still inline in `lights.rs`).

## Done (2026-12-04)

Two of the items were defects rather than gaps, and are fixed:

- **A physical flexi, grass or tree got the wrong collider.**
  `gather_object_geometry` multiplied every vertex by the object scale, but
  only a rigid prim's geometry holder carries that scale: a flexi prim's and a
  grass clump's geometry is already in metres under an identity holder, and a
  tree's holder carries the reference's magnitude-of-scale radius, its yaw and
  its trunk nudge. It now carries each vertex through the holder's own
  `Transform`, which is what the faces render through. Pinned by three ECS
  tests (scale once and linkset children skipped, identity holder, tree
  holder).
- **A screenshot run ran on the default when a setting did not parse.**
  `ScreenshotSchedule` read `SL_VIEWER_SCREENSHOT_{DELAY,INTERVAL,FRAMES}` and
  `SL_VIEWER_LOGIN_TIMEOUT` with `.parse().ok().unwrap_or(default)`, and took a
  negative or non-finite number as given. A set but unusable value is now a
  refused configuration: the run ends before its first frame with
  `harness-status.json` `ok: false` naming every bad variable, the way
  Firestorm's harness refuses one. The cadence is `ScreenshotSchedule::step`
  (a `ScheduleStep` per frame, over a `SceneReading`), tested for the settle
  hold, the interval, exactly `max_frames` captures, `HoldForSaves` before
  `Finish`, the busy-scene timeout, the login timeout and the grid-less replay.

The rest is tests, with these extractions:

- `on_avatar_ground_floor` (the landing check behind `avatar_at_ground_floor`),
  `clip_axis`, `collider_extents`;
- `primary_face_fold` takes the drag's objects rather than the whole drag
  (`GizmoDrag::primary_rot` folded into it); tests for it, `clamp_corner_factor`
  (a saturating object clamps the selection, nobody leaves the limits),
  `off_line_distance`, both tick ladders, and `parent_local_point` /
  `parent_local_rotation` through a hierarchy built the way the object spawn
  builds it (a part on the root and one a level down);
- `edit_undo`'s owner-mask decode (modify alone, move alone, neither, mixed);
- `InventoryFilter::passes`: each box alone against every type, the cutoff
  instant, the AND of all dimensions, the spinner sum and cap;
- `prettify`, and the wearable header the Save path writes from the item;
- `step_highlight`'s wrap;
- `rank_local_lights` extracted from `drive_local_lights` (ranking, the dark
  skip, the budget, the one-metre floor);
- `GpuPickPipeline::new` so a test can specialize it: reverse-Z
  `GreaterEqual`, no culling, the one `Rgba32Uint` target at the readback's
  16-byte stride, and the skinned variant refusing a mesh without joints;
- `parse_sl_vec3` now refuses a non-finite coordinate and names the bad one;
  `replay_camera_start_at` is tested.

`resolve_login_uri` was no longer duplicated between the two REPL binaries (they
share `sl-repl-cli`), but the viewer still had its own copy and its own grid
table. Both now live in `sl-repl::login_grids` beside `Avatar`
(`BUILTIN_GRIDS`, `builtin_login_uri`, `resolve_login_uri`, `UnknownGrid`),
which the viewer's login screen re-exports and both binaries call.

Already covered before this round (no change): `Page::append_reply`,
`WorldMapTiles::{request,drain,state}`, `parcel_owner_label`, the parcel-audio
autoplay decision, `edit_texture_align`'s functions, and `menu.rs`'s
navigation (end to end). Gone since the audit: `arrow_scroll_delta`,
`day_cycle_summary`. `expiry_text`'s translator-free half is `expiry_date`,
tested.
