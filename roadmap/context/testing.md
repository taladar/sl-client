# Context — the viewer test harness

Non-task prose for the automated visual / interaction / full-stack test
harness that replaces manual "log in and squint" verification of the Bevy
viewer. Tasks carry the `viewer` topic (viewer-side mechanism and tests) or
the `test` topic (fake-grid fixtures, determinism, conformance). Read this
before working any `viewer-render-*`, `viewer-*-interaction-*`,
`viewer-world-test-*`, `viewer-fake-grid-*` or `test-fake-grid-*` task.

Above tier F sits tier **E, end-to-end** (the real viewer — binary or
in-process App — driven by semantic locators, several viewers per test): see
[context/automation.md](automation.md).

## The tier rule

**A test lives in the lowest tier that can produce its failure.** This
replaces the older convention that "viewer phases verify with a live run
against the local OpenSim grid" (see `viewer.md`) and the fake-grid book
chapter's "the Bevy tier stays a smoke test". A live run is the exception,
reserved for what no tier below can reach, and is repeated through the
fake grid where content must be repeatable.

| Tier | App | Sees | Cost |
| --- | --- | --- | --- |
| G — geometry | `render_test.rs` CPU app | meshes, samplers, transforms, logs | ms |
| U — UI layout | `sl-viewer-testkit::LayoutTest` | bevy_ui layout, text measure | ms |
| I — interaction | `InteractionTest` over U; `WorldTest` fixture world | picking, drags, gizmos, pies, floaters, camera input | ms |
| R — render matrix | `render_readback.rs` GPU app + `ViewerRenderPlugins` | pixels of registered scenes under context axes | seconds per capture |
| F — full stack | viewer plugin groups + in-process `sl-fake-grid` + readback | grid sequencing: arrival, CAPS fetches, teleport, crossing, NPCs | tens of seconds per test |
| B — baselines | recorded derived facts, opt-in | "has this moved by accident" | ms |
| E — end-to-end | `sl-e2e` `Stage`: fake grid + N whole viewers (process or in-process), driven by `sl-viewer-driver` | what only the whole app, or several of them, can break | tens of seconds per backend |

Tier I is the `SlEvent`-in / `SlCommand`-out seam: everything downstream of the
network reads `SlEvent(SessionEvent)` messages and everything outbound is a
`SlCommand`, so a fixture world needs no socket. Tier F is for what only grid
*sequencing* can break: arrival ordering, the CAPS fetch paths, teleport /
crossing hand-overs, `KillObject` timing, multi-region offsets, in-flight asset
leaks, NPC appearance delivery. Tier E is for what needs the whole assembled
viewer — its real input path, its binary's signal handling and command line, its
automation endpoint — or two viewers watching each other. Its tests live in the
modules of the one `e2e` test binary (`sl-client-bevy-viewer/tests/e2e/`,
filtered by area with `-E 'test(/^objects::/)'`) and run once per backend
(`SL_E2E_BACKEND=process|in-process|both`, default both), each backend — and,
under `#[stage_test(each_fake_flavour)]`, each fake flavour — a nextest test of
its own made by `#[sl_e2e::stage_test]`, in nextest's `e2e`
group, three at a time: each stage has its own fake grid and viewers, every
viewer process with its own XDG tree, so stages share nothing, and a stage waits
on observations, never on wall time or frame counts. Viewers run without the
Khronos Vulkan validation layer (`.cargo/config.toml` sets `WGPU_VALIDATION=0`;
under it a frame took six times as long), except in
`validation::test::the_catalogue_scene_passes_the_vulkan_validation_layer`,
whose `StageBuilder::vulkan_validation` fails the run on any report of the
layer. Stage viewers also keep Bevy's render thread (`--headless-render-thread`,
`WindowMode::Headless::render_thread`), so a frame costs the longer of the main
and render worlds rather than both; the full-stack harness and screenshot runs,
which capture frames by count, keep one update to one rendered frame. A stage
that fails only beside others has a real race. Reproduce it alone under load
(`systemd-run --user --scope -p CPUQuota=15%`). The same tests run against a
live grid with `SL_E2E_GRID=opensim|aditi` under
`cargo nextest run --profile live`, which never kills a slow test (a killed test
strands its avatars on the grid) — never in the commit hook, which leaves it
unset: the fake grid; a test that needs the fake grid's control handle or scene
says so (`Need`) and skips there with its reason. `--profile live-opensim` or
`live-aditi` runs the live tests side by side, each on the avatars rationd
assigned it from the grid's account pool (`ration-claims` in
`.config/nextest.toml`, read from `RATION_UNITS`).

## Shared foundations

- `sl-client-bevy-viewer/src/viewer_plugins.rs` — the six plugin groups
  (`ViewerUiPlugins`, `ViewerInputPlugins`, `ViewerWorldPlugins`,
  `ViewerEditPlugins`, `ViewerRenderPlugins`, `ViewerShellPlugins`) shared
  by `run()`, the readback rig, `WorldTest` and the full-stack harness.
  A plugin never appears in two lists; a headless app takes the ECS half
  of a split plugin (`PickRegistryPlugin`, `PieMenuCorePlugin`).
- `sl-client-bevy-viewer/src/pixel_oracle.rs` — `Frame`, `Projected`,
  verdicts and the colour/coverage/luminance/difference oracles. Pure
  functions with synthetic-frame teeth tests.
- `sl-test-assets` — procedural pixels and geometry (checkers, solids,
  JPEG2000 encoding, a unit cube mesh, mini avatar bakes) consumed by both
  the no-grid `SceneAssets` and the fake grid's asset source, so "the
  checker is red/green" means the same thing in every tier.
- `sl-test-meshes` — the mesh fixtures `sl-test-assets` re-exports as
  `mesh` and `rigged`: the unit cube, and every rigged fixture in the
  workspace (the cylinder, the render baseline's strip, the malformed
  rigs). Its own crate, depending on `sl-mesh` alone, because the viewer
  links the render scenes as an ordinary dependency and whatever the
  strip's generator depends on ships in it.
- `sl-viewer-world-view/src/quiescence.rs` — `scene_is_quiet` (asset
  managers' in-flight counts) and the readback rig's `settle()`
  (pipelines compiled, probe bursts complete, timeline reached, clock
  held). A capture taken before the scene settles is a flake, not a test.
  The two are **different quiets** and the full-stack tier waits for both
  in that order: a frame taken while a texture is still decoding shows an
  untextured face, and one taken while a pipeline is still compiling
  shows nothing at all.
- `sl-viewer-world-scene/src/day_cycle_fixture.rs` — `DayCycle`, a tier-G scene
  app whose **day cycle advances between frames**. It exists because a whole
  class of scene defect is invisible to every harness above: the screenshot,
  readback and cross-check tiers all pin `SL_VIEWER_SKY_DAY_POSITION`, and under
  a pinned sun a system that rewrites its target every single frame is
  indistinguishable from one that never writes. So this fixture records the
  *writes* — resource change ticks and `AssetEvent::Modified` — rather than the
  values, and owns its own clock (it pins the position its own simulated region
  time quantises to) so the assertions do not depend on where the wall clock
  started. Three fixed defects were found without it; it is where the next one
  of that shape should fail.
- `sl-fake-grid/src/marker.rs` — `marker(name)` / `marker_name` /
  `MARKER_METHOD`: a `GenericMessage` on the method
  `sl-fake-grid-marker`, sent by the grid purely so a test can wait for
  it. UDP is ordered per circuit, so a marker sent after a `KillObject`
  arrives after it and the client having seen the marker means it has
  seen the kill. This is how the full-stack tier synchronises with
  grid-side work instead of sleeping for a plausible number of
  milliseconds; the scripted timeline emits the same message from a step.
- `sl-fake-grid` is reproducible on demand:
  `FakeGridBuilder::deterministic(seed)` seeds every minted identifier (session,
  secure session, circuit code, capability tokens, agent and region ids, and
  the object keys and inventory item ids a write path mints) and
  `FakeGridBuilder::clock(now)` replaces every grid-side stamp — nothing in the
  crate reaches for `Instant::now()` on its own, and
  `sl_fake_grid::tokio_clock()` is what a paused-timer test passes. Tier F
  records the grid produces are therefore comparable run to run.
- The region's world is **the region's**, not each session's: one
  `SceneFixtures` behind one lock on the `RegionEntry`, so a rez by one avatar
  is an object the region's other avatars see. The scenario states what the
  region starts as; the store is what it has become. Two regions never share
  one, which is what a handover needs. A write publishes a `RegionUpdate` and a
  per-session watcher turns it into the `ObjectUpdate` / `KillObject` each other
  circuit needs, because there is no simulation loop to sweep for it.
- **An asset id names bytes.** `sl_test_assets::inventory` is one real body per
  inventory class the workspace can write one for, with the id an item declares
  and a *second* body of the same class; the stock scenario seeds one item per
  entry. A round trip that re-fetches the id it was handed proves nothing if
  the bytes never changed — a grid that swallowed the save and one that stored
  it answer identically — which is why there are two. `uploads.rs` folds every
  completed save (the two-stage CAPS uploader, the legacy UDP transaction
  upload, and the `UpdateInventoryItem` that binds it) into the grid-wide store
  and repoints the item that named it; a task item resolves through its own
  `asset_id` against that same store, so an item **dropped into a prim at
  runtime** — minted a fresh id no fixture could have stated bytes for — can be
  read back at all. The classes that deliberately have no fixture are listed
  with the reason in `inventory::unsupported_classes()`, and a crate test fails
  a class that has both a body and a recorded reason, or neither. Every body
  is checked by its class's decoder, the gesture's (`sl_wire::GestureAsset`)
  included.
- **A client's edits land**, in three modules under that same lock:
  `object_edits.rs` (the build floater), `parcel_edits.rs` (About Land and
  the land a client buys, deeds, abandons or reclaims) and `estate.rs` (the
  Region/Estate floater, which is one message and a switch on a method name).
  The thing to keep straight is *which message carries the change back*: an
  object has two records travelling in two messages — the `ObjectUpdate` for
  its motion, material, click action and flags, and `ObjectProperties` for its
  name, description, category, sale state and permissions, which the update
  carries none of — while a parcel has one record that a
  `ParcelPropertiesUpdate` re-asserts whole. An estate command from an agent
  with no estate power is refused **in silence**, as OpenSim refuses it, which
  is what makes the gate observable at all.
- **The region's other avatars are told**, each surface by its own
  subscription: an object's properties reach the sessions holding it
  *selected* (a prim's contents serial rides on that record and nowhere
  else), a parcel reaches the avatars standing on it, a region's
  configuration reaches everyone. There is nothing to arbitrate with —
  Second Life has no edit lock, so a conflict is the steady state and
  last-write-wins is the whole policy — which makes converging the viewer's
  job and the unsolicited push its only material. The property under test is
  therefore not "who won" but that a viewer's *next* write carries the pushed
  values for the fields it never touched; `client_end_to_end` stages one
  two-avatar case per surface, which a live grid could not, since without
  locking its interleaving is luck.
- `sl-conformance`'s **offline tier** — the same fake grid, asserted on the wire
  instead of in pixels. `Grid::FakeSl` and `Grid::FakeOpensim` — the same grid
  imitating either live one — start a grid inside the test process (the
  catalogue region plus the border scene east of it as its neighbour) and
  synthesise the credentials that reach it, so the ordinary login path runs
  offline; the cases named in `fake::OFFLINE_CASES` are `#[tokio::test]`s in
  `sl-conformance/tests/offline.rs`, one per case **and fake flavour** (every
  offline case declares both `FakeSl` and `FakeOpensim` unless
  `fake::SINGLE_FLAVOUR` names it), each on its own grid. A case belongs there
  when **every fixture it needs is offline** *and* it **bites** — a case that
  passes by recording `partial` costs suite time to assert nothing, which is why
  `agent-alert` and `server-error` are not in the list despite passing. Where a
  case branches on `is_opensim` to *require* what a region it controls must
  contain, `support::content_is_ours` is the predicate (OpenSim or fake, not
  aditi). A per-grid answer is a `measured::Measured` constant, which holds each
  flavour to the live grid it imitates. The `cargo test` run writes no record;
  `sl-conformance run-offline` records both flavours, and the reporter's default
  columns (`Grid::REPORTED`) set each live grid beside its fake twin. Four cases
  live here and nowhere else, because a crossing needs the harness to speak as
  the simulator (`TestContext::fake()`, `None` on a live grid) and two adjacent
  regions no live grid reliably offers.
- `sl-crosscheck` — the Firestorm cross-check runner: one in-process fake
  grid on a fixed port with a named scenario, both viewers run against it
  in turn with the same capture size, layers, camera and day position, and
  a run directory of frames, scene dumps, `harness-status.json` and
  `run.json`. The runner collects and never looks at a pixel; the
  comparison is its own binary, `sl-crosscheck-report <run>`, which writes
  a contact sheet, a difference image per frame and a scene-dump diff into
  `<run>/report`. It is developer-facing and never a gate. Both viewers write
  `harness-status.json` before logging out (ours is
  `sl-viewer-world-view/src/harness_status.rs`), because a viewer that
  never got in world still writes a full set of black frames on schedule —
  "the run did not happen" and "the viewers differ" must never read the
  same way. A viewer is asked to quit (`SIGTERM` → logout grace →
  `SIGKILL`), never killed outright: a stranded grid session makes the
  *next* run fail to log in.
- `sl-viewer-testkit/src/baseline.rs` — the one baseline format for UI
  and render facts (`baselines/<crate>/<tier>/<id>.toml`, bless with
  `SL_VIEWER_BLESS_BASELINES=1`). A tier keeps its own opt-in list of
  baselined subjects, each with a reason, and asserts
  `baseline::orphans(krate, tier, &known)` is empty so a recording cannot
  outlive its subject. Record only what does not depend on the machine: a
  pie label's angle is the widget's maths, its radius is the font's
  metrics.

## Rules every check follows

- **No golden images.** Pixel-exact comparison across drivers turns the
  suite into a driver-version detector. Assert what is decidable: where a
  known colour landed (dominant-channel classification at projected
  points), coverage of a projected silhouette, luminance orderings against
  a calibration plate, A/B differences between an effect on and off,
  symmetry where the geometry declares it.
- **Teeth.** Every new check ships a paired test proving it fires on a
  known-bad case and stays silent on the good one. A check that cannot be
  shown to bite is decoration.
- **Expected verdicts are rules, not per-cell tables.** A subject under
  an opaque occluder is `Hidden`; under a translucent one `SeeThrough`;
  otherwise `Visible`. A scene overrides a rule only with a `reason`.
- **Determinism before serialisation before exclusion.** GPU tests stay in
  the pre-commit `nextest` run: the `gpu` test-group in
  `.config/nextest.toml` runs one GPU app at a time (beside up to three e2e
  stages and two other tests) and `gpu_lock()`
  serialises plain `cargo test`; the rig disables pipelined rendering,
  drives time with `TimeUpdateStrategy::ManualDuration`, and holds the
  clock for the captured frame. Wall time is not a design constraint yet
  — long pre-commit test runs get dealt with when they actually become a
  problem, not before; the generated all-pairs sweep is the one opt-in
  exception (`SL_VIEWER_RENDER_MATRIX=full`). To keep that judgement
  evidence-based, ggh's check-timing report (`ggh timings`) displays the
  last measured duration for each check, and deliberately never
  overwrites a non-skipped number with a skipped run's number — so the
  recorded cost of a test stays the cost of actually running it.
- **Tests keep RADV's command buffers in system memory.** The nextest
  setup script `scripts/nextest-radv-nosam.sh` sets
  `RADV_PERFTEST=nosam` for every test and the viewers it starts, unless
  the variable is already set. Without Resizable BAR another open viewer
  can otherwise slow the tests that draw several times over. It is a
  driver debug option and a workaround for the tests only, so check it
  again if they slow down beside a viewer after a Mesa update. Use
  `RADV_PERFTEST= cargo nextest run` to test with RADV's own choice;
  plain `cargo test` does not run the script.
- **Capture budgets are a registry guard.** A sweep declares its capture
  budget and the registry test fails when a new subject or axis exceeds
  it — before anyone pays the GPU time. Each matrix test may take at
  most `CELLS_PER_TEST` cells as well, because nextest stops a GPU test
  at a fixed time: a larger sweep is dealt out to several tests
  (`dealt_tests!`). The opt-in all-pairs sweep is not.
- **A frame is read only after the probes captured the scene as it is.**
  `settle` asks every reflection probe for new captures before it
  returns (`recapture_probes`), because a held clock never makes the
  default probe due. `warm_up` does not, and is only enough before
  `frame_at`, which settles before it reads.

## How to add …

- **a render subject**: register a `RenderScene` with `subject:
  Some(SubjectSignature { marker, points, translucent, emissive })` and
  the `applies` axes; the R0 canonical sweep and every listed R1 axis
  pick it up. Its bounds are measured from the geometry tier, never
  declared. A self-staged scene (`subject: None`) is captured with the
  bare rig, takes no contexts and is listed with its reason in
  `render_matrix.rs`'s `SELF_STAGED`.

- **a context axis**: a slot on `ContextSet` (and an `Axis` variant if
  subjects declare it), a stage builder in `render_stage.rs::stage`, an
  `expectation()` rule, and the budget it adds. A **toggle** is a
  `Toggle` value used only in curated R2 cells; each toggled cell is
  checked against the same cell untoggled and must differ.

- **an interaction test**: `InteractionTest` (UI) or `WorldTest` (world)
  from the testkit / viewer crate; address a widget by **locator** where the
  crate can reach `sl_viewer_automation::in_app` (`click`, `fill`, `press`,
  `locate`, `expect_*`, `click_while_disabled` — the end-to-end tier's
  engine and actionability, in the `&mut App`), else drive the pointer with
  `hover`/`click`/`drag`/`type_str`; assert effects via `Recorded<M>`
  drains and entity queries, never via widget internals. The fixture
  world comes in folds — `world_app` (world group only),
  `…_with_edit`, `…_with_hud`, `…_with_input` (the camera / action /
  movement group), `…_with_ui`, `…_with_ui_and_edit`,
  `…_with_ui_and_input`, `…_with_ui_and_inventory` (the real inventory
  window, for the drag-and-drop flow) — and a test takes the smallest one
  that can produce its failure. A `Recorded<M>` drain lags the write by a
  frame — the copying system is an unordered `Update` system — so step one
  update past the input that produced the message, or an effect that did
  happen reads as "the key did nothing".

- **a drag-and-drop test**: `drag_drop_tests` in `world_test.rs`. The drop
  target is whatever the **world tier's own drag pick** last resolved
  (`DragPickActive` / `DragWorldPick`), not a ray cast from the drop
  observer, and that pick runs at ~15 Hz off the 16 ms fixture clock and
  answers a frame later — so a drag rests on its target for a couple of
  dozen frames before it releases or is read. That rest also carries it
  past a prim's re-tessellation — which used to leave it with no faces at
  all for a frame, and a pick answering `None`, until a rebuild started
  keeping its face entities ([[viewer-prim-rebuild-drops-a-click]]).

- **a context-menu dispatch test**: open the pie with a **real
  right-click** (`world_test::right_click_at`), so the stashed target is
  the one the classifier resolved, then write the `UiAction` the slice
  emits rather than clicking its label — the label→action half is already
  pinned by the per-menu compass-address tables and, end to end, by
  `a_pie_slice_clicked_in_world_sends_its_command`. `pie_dispatch_tests`
  in `world_test.rs` is the worked example.

- **a fake-grid fixture**: a `PrimFixture`/`NpcFixture` in
  `sl-fake-grid/src/fixtures/`, named in the catalogue so the viewer
  harness, the conformance fake-grid branch and the Firestorm
  cross-check binary all see the same region. The ground is not scenario
  content but region content: `RegionConfig::terrain` carries a
  `TerrainFixture` (`sl-fake-grid/src/terrain.rs`) whose `Heightfield`
  answers both the LAND patches of the arrival burst and the estate RAW
  download, so "the ground is at 25 m" means the same thing on both
  paths.

- **a full-stack test**: `ViewerHarness::start(fixture)` then `login()`,
  drive the grid through `grid(...)`, `mark(name)` after the grid-side
  work and `wait_marker(name)` for it, `look_from(eye, target)` to frame
  a subject, `capture()` and read it with the pixel oracles; return `Ok`
  with a log line when `capture()` answers `None` (no adapter). `capture`
  waits for both quiets — every asset store's in-flight count
  (`SceneQuiescence`) and then the render's `settle()` — so a test never
  waits on a duration. Two facts about this tier's frames that do not
  hold in the readback tier: the **alpha channel is the glow mask, not
  opacity**, so every capture is `all_transparent` and comparisons
  discard alpha; and the readback observer must be attached to its own
  entity, because the full viewer runs other readbacks (the GPU pick, the
  GPU avatar palettes) that a global observer would drain into the frame
  slot.

  The harness is **the viewer the user runs**: it is built through
  `ViewerAppBuilder` (`sl-client-bevy-viewer/src/assembly.rs`), the
  same assembly as the binary — all six plugin groups, the avatar asset
  library, the bundled fonts, the media plugins (both engines off:
  enough for the `ObjectMedia` fetch, not for a surface's first paint,
  which needs a Chromium process a test binary has no helper to start) —
  with the options a test must set: `WindowMode::Windowless` (no window,
  no event loop, the render inline), `Storage::Ephemeral` (no settings
  read or written, no chat logs, no inventory cache), no audio device,
  and the render overrides **stated**, including the **day position**.
  That last one is pinned because the sky follows a clock no test
  controls; it is pinned at
  `0.5`, which on the synthesised preset cycle is midday (`0.0`
  midnight, `0.25` sunrise, `0.75` sunset — it was `0.25` for a while,
  and a scene lit at dawn is dim enough that a coloured avatar
  classifies as no marker colour at all). Pinning **replaces** the
  region's own day cycle, so a test whose subject is the environment
  takes `HarnessOptions::following_the_region_environment()` instead.

  **Any test that compares two captures should `hold_clock()` first** and
  take its frames with `capture_after(seconds)`. Live, the gap between
  two captures is however long a settle took — which for a two-second
  looping animation can be the same pose twice — and the scene is never
  still between them: the cloud layer drifts and the reflection probes
  re-capture, which measured a tenth of a control patch changing on its
  own. With the clock held, the only thing that moved is what the test
  moved.
