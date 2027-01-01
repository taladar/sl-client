# Driving the viewer: automation and end-to-end tests

The viewer can be driven like a browser under Playwright: a test (or a
person at a shell, or an agent) finds UI elements and in-world objects by
what they *are*, plays real input at them, and reads back text, state and
models — with no human in the loop and no window on the desktop. This
chapter is the map of that tier; the design notes and their history live in
the roadmap's `context/automation.md`.

Every lower test tier cuts the app somewhere (see
[The viewer test harness](test-harness.md)). This one runs the **whole**
viewer — the real binary, or the same App built in the test process — so it
is the tier for what only the whole app, or several of them, can break.

## The pieces

| Crate | What it is |
| --- | --- |
| `sl-automation-proto` | The vocabulary: locators, requests, responses, probes, the selector grammar. Pure serde, no Bevy. |
| `sl-viewer-automation` | The in-viewer half: the semantic model, the locator engine, the executor, the transports. |
| `sl-viewer-driver` | The async client a test or a tool holds: one `Viewer` per viewer, over either transport. |
| `sl-viewer-launch` | Starting and stopping viewer processes, each confined to its own directory. |
| `sl-e2e` | The `Stage`: a fake grid plus N logged-in viewers per test, and the teardown. |
| `sl-viewer-ctl` | The driver from a shell. |

```text
 test (cargo/nextest)          sl-viewer-ctl (shell / agent)
        |                               |
   sl-e2e Stage --------------- sl-viewer-driver
   | fake grid (in process)        |
   | N viewers --------------------+- in-process transport -> ViewerApp
   |                               +- remote transport (JSON lines, Unix socket)
   |                                           v
   +------------------------------> viewer process --headless --automation-socket
```

## The semantic model

The automation never addresses a pixel. It reads a **semantic tree** built
on request from the UI's entities — the same tree the viewer hands AccessKit
for screen readers. Each node has:

- a **role** (`button`, `checkbox`, `textbox`, `combobox`, `slider`,
  `spinbutton`, `colorwell`, `tab`, `menuitem`, `listitem`, `treeitem`,
  `window`, `text`, `image`, `document`, …), from a widget's `Semantic`
  component or inferred from the stock Bevy widgets;
- a **name** as the user reads it, and its **Fluent key** where it came
  from a translation — the locale-independent way to address a node;
- a **test id**: the entity's `Name` (`floater:build`,
  `build-pos-x:field`);
- **states** (`disabled` — inherited from any ancestor, `checked`, `selected`,
  `expanded`, `focused`, `hovered`, `read_only`, `busy` — also inherited, a
  browser view whose newly arrived document has not presented yet, or the
  inventory list while a typed search waits out its debounce), a **value** (a
  field's text, a combo's choice, a slider's or a spin button's number, a
  colour well's `#rrggbb`), a text node's **colour**, its **bounds** in logical
  pixels and its **visibility** (`visible`, `hidden`, `clipped`, `off_screen`,
  `covered`).

A widget the model cannot infer says what it is with a `Semantic` on its
root at spawn (`sl_viewer_ui_core::semantic`). A list row is named by its
cells, not by a button inside it; a browser view is a `document` named by
its page's title and valued by its address. A numeric field with step
arrows (`ui_spinner`) is a `spinbutton`: `fill` types into it like a
`textbox`, and its two arrows are buttons beside it in the spinner's
group (`{element}:spinner`), `{element}:up` and `{element}:down`, called
"Increase" and "Decrease".

## Locators and selectors

A locator names nodes by role and attributes, scoped by `within`; a world
locator names avatars, objects or attachments by name, owner, id or nearness.
Both have a string grammar, and a failure prints the locator in it so it can
be pasted back:

```text
window[test_id=floater:build] >> button[name_key=build-apply][enabled=false]
window[test_id=floater:inventory] >> treeitem[name="Stage Notecard"]
listitem[name~=Seated][nth=0]
object[name=Door][near=own_avatar][radius=5]
```

`~=` is "contains"; a value is bare when it is plain and quoted otherwise.
The state filters are `enabled`, `checked`, `selected`, `expanded`, `focused`
and `drawn`. The last is any visibility but hidden, which picks the shown
screen's menu bar (`menubar[drawn=true]`) while another screen's bar is kept
hidden; a menu path scopes its first step that way.

**Locators are strict**: an action on a locator that matches two nodes is an
error listing both, never "the first one". Name a row (`[name~=…]`) or pick
one (`[nth=0]`).

## Actions, waits and probes

Requests go into the viewer's `AutomationQueue` and are answered from it;
nothing runs while none are queued.

- **UI actions** — `click` (left, right, double, and with `modifiers` held:
  `ctrl` toggles a row of a multi-select list, the driver's
  `click_holding`), `hover`, `fill`, `press`
  (a key or chord; `hold_frames` keeps it down), `drag_to`, `drag_by`,
  `select_option`, `menu_path`, `open_floater`. Before every action the
  target must be attached, visible, *stable* (unchanged for a few frames),
  enabled, for a click not `busy` (Chromium keeps the old page on screen and
  drops input to a newly arrived document until its first contentful paint,
  so a click on a page whose address just changed would be lost; and a row
  of the inventory list still shows the old results for 150 ms after a
  search is typed, so a click aimed at it lands wherever the new results put
  something else), and the one
  a hit test at its aim point lands on; a scroll area or a virtual list is
  scrolled to bring it into view. Input goes through the
  real input path (`sl_viewer_ui_core::synthetic_input`), so a test that
  says "a disabled button does nothing" can fail.
- **World actions** — `touch`, `double_click`, `open_pie`, `hover`,
  `select`, `shift_select`, `place` (rez with the Create tool), `drop_from`
  (a drag from a UI node). An aim point is a projected point the viewer's own
  pick resolver confirms lands on the target; a target nothing reaches is
  framed by the camera ("reveal") and looked at again until the deadline,
  and framed again where the camera has settled and still no click reaches
  it. `open_pie` ends when a pie is open, not when the click is played: a
  click that puts none up within 30 viewer frames is played again, counted
  in frames rather than seconds so a starved viewer's slow pie is not
  clicked over. A `drop_from` finds its source node again once its target
  is aimed at, just before the press: framing the target, or a list
  narrowing to a search, may have moved the row in between.
- **Ground actions** — the same gestures (but no select) on a point of the
  ground: `viewer.world().ground("Next Door", 20.0, 128.0).double_click()`.
  Bare ground has no id, so it is addressed by a region's name and a
  position in it; the height is the terrain's. The pick must find the ground
  at that point, so an object, an avatar or water standing on it, or a UI
  node over it, makes it not actionable. The answer is where the click
  landed, in that region's metres. `drag_to(x, y)` drags from the point to
  another of the same region (the Land tool's drag-select): both ends are
  aimed from one camera pose, and a reveal frames the two together. The
  same point twice is a press held in place.
- **Waits** run in the viewer, a predicate over the model each frame with a
  frame and a wall deadline: a node attached, detached, visible, hidden,
  enabled, disabled, checked, focused, holding a text; a world thing present
  or gone;
  a probe's readout holding a value at a JSON pointer. A test never sleeps.
- **Probes** read the viewer's models, not its widgets: `agent` (region,
  position, seat, teleport, camera mode and eye, heading; the position is
  the one the current region reported, absent after a teleport or crossing
  until the destination has reported the own avatar, which `quiescence`
  waits for too), `status`,
  `conversations`, `notifications`, `selection`, `inventory` (one folder by
  name path), `inventory_tree` (every folder of a tree by id — what
  `sl-viewer-ctl inventory [--library] [--wait-loaded SECS]` prints; the
  viewer's model holds a folder's items once the UI has paged it, so a whole
  tree is read after a search query has swept every folder), `quiescence`
  (outstanding work, bucket by bucket), `environment` (the sky and water
  drawn, a cross-fade under way, the editors previewing, and the local
  layer's day, sky and water tracks, each named with the settings asset it
  was loaded from, so a test can tell two assets of one name apart, and
  whether Pause Clouds holds the clouds still) and
  `world_map` (the
  regions the map was told of, each item layer with its counts and whether
  an item is drawn, and the tiles ready, pending and absent — what
  `sl-viewer-ctl world-map` prints; the map is one composited image, so
  none of this is a widget), `parcel_media`, `mirrors` (whether
  realtime mirrors are on, and each mirror prim captured live with how
  often its reflection was re-rendered since it was bound — what
  `sl-viewer-ctl mirrors` prints; a reflection is a render, no widget),
  `particles` (each particle source's cloud by its object's full id: its
  render entity, its live particles, whether it is drawn, the frames it
  drew particles in, and how often it went empty or a re-tuned system
  restarted it — a steady stream keeps one cloud and never empties, so a
  climb in either count is a flicker; what `sl-viewer-ctl particles`
  prints), `materials` (each face wearing a glTF render material, by its
  object's full id and face index: the material asset it names, whether that
  asset is loaded, loading, unavailable or never asked for, whether the grid
  layered an override on it, whether the Build window's Material mode hides
  it, the asset's own factors and what the face's material draws — so "the
  asset never arrived" and "it arrived and was not drawn" read apart; what
  `sl-viewer-ctl materials` prints), `wind` (the ambient wind noise:
  whether it is heard, how far it has faded in, the region's wind at the
  agent, the apparent wind, the gain, frequency and pan the noise glides
  towards, and whether a mixer plays it — worked out with no audio device
  too, so a headless run reads it; what `sl-viewer-ctl wind` prints) and
  `animations` (each avatar in view with a body, by agent id, and each
  animesh, by its root's full id, with what it plays, the most recently
  started first: the animation's id, the grid's sequence number for it, how
  many seconds into it the viewer is, its length and whether it loops once
  its asset has decoded, and whether it is easing out; what
  `sl-viewer-ctl animations` prints).
- **Settings** are read and written by the key the settings store keeps
  them under (`ReadSetting` / `WriteSetting`, `Viewer::setting` /
  `set_setting`, `sl-viewer-ctl setting <KEY> [VALUE]`): a value is the bare
  JSON of the setting's kind, a key that is not registered and a value of
  another kind are refused, and a write goes through the store — so a test
  takes the draw distance down with `RenderFarClip` and the viewer tells the
  grid, as it would for the slider. The write lands in the scope whose
  value is in force, and a stage's settings are its own run's.
- **Streams** — the event log (session events, outbound commands, UI
  actions; sequence-numbered, read by cursor or subscribed to) and the
  warnings and errors logged since a cursor.

## Failures explain themselves

Every error carries the candidates, a tree excerpt around the locator's
scope, the event log's tail and the warnings logged while it ran. The driver
saves them under its artifact directory as `<NNN>-<action>/screenshot.png`
(the locator's matches outlined), `tree.txt` and `events.txt`. Start there:
the screenshot usually says in one glance whether the thing was covered,
scrolled away or never built.

## The two transports

- **In process**: `InProcessHost` builds each viewer App
  (`ViewerAppBuilder`, see the `sl-client-bevy-viewer` assembly) on a thread
  of its own and steps it there continuously, so viewers never take turns;
  `Viewer::over_link` talks to one. A viewer stuck in a frame or its build
  answers nothing, so the host bounds every wait on a thread: a build
  `BUILD_TIMEOUT` (300 s), a `with_app` closure `TASK_TIMEOUT` (60 s), the
  host's stop `STOP_TIMEOUT` (180 s). A thread that overruns is named in the
  error and left behind, detached. Bevy's task pools are process-wide and its
  executor runs systems only on pool threads, so a blocked system takes a
  thread from every viewer. The host therefore creates the compute pool with
  at least `MIN_COMPUTE_THREADS` (8) threads however few CPUs or how small a
  CPU quota the process has, and warns if something built a smaller pool
  before the first viewer. An exited viewer's App stays on its thread, for
  what is still to be read from it, until `InProcessHost::release` drops it
  (bounded by `STOP_TIMEOUT`) or the host stops. A stage releases a session
  as soon as it has logged out: a relog builds a new App, and a test that
  kept every session it relogged held them all at once (three aditi sessions
  in one test process reached 23 GiB and were killed for memory). glibc's
  malloc then kept most of what a released session freed without reusing it,
  so the `e2e` test binary allocates with jemalloc, under which each release
  comes back to the same size. The stage logs the test process's `RssAnon`
  before each in-process logout and after each release.
- **Remote**: a viewer started with `--automation-socket [PATH]` serves one
  JSON request per line on a `0600` Unix socket; `Viewer::connect` talks to
  it. Requests that play input need `--headless`.

The driver depends on the protocol and tokio only, so a test chooses the
backend by environment, never by rewriting.

## Headless and watched

`--headless` renders into an off-screen window (a marker the Bevy fork adds,
`OffscreenWindow`): no OS window, no compositor, no desktop input, a private
clipboard, the rendered frame readable as a screenshot. `--watch` adds a second,
view-only window showing that frame to a person. A headless viewer puts no file
chooser on the desktop; the test answers it (`answer_file_dialog`).

## The stage: end-to-end tests

An end-to-end test lives in a module of the one `e2e` test binary,
`sl-client-bevy-viewer/tests/e2e/` (one module per area, so the viewer is
linked into one test binary, not one per file), and builds a `Stage`:

```rust,ignore
#[sl_e2e::stage_test]
fn the_about_window_names_the_simulator() -> Result<(), StageError> {
    StageBuilder::new("about_window")
        .viewer_binary(env!("CARGO_BIN_EXE_sl-client-bevy-viewer"))
        .viewer("Alpha")
        .run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let _opened = alpha.menu_path(&["menu-bar-help", "menu-bar-about"]).await?;
            let block = alpha.ui().window("about").test_id("about:info:support-block");
            let _shown = alpha
                .expect(&block)
                .to_contain_text("Simulator version: sl-fake-grid")
                .await?;
            Ok(())
        })
}
```

`#[sl_e2e::stage_test]` in place of `#[test]` makes the function one test per
backend, `<test>::in_process` and `<test>::process`, each running the stage on
its backend alone. A stage's two cold runs then spread over the `e2e` group's
threads instead of following each other inside one test, and a failure names
its backend. A test of both fake-grid flavours takes the flavour as its one
argument under `#[sl_e2e::stage_test(each_fake_flavour)]`, which makes four
tests (`<test>::second_life::in_process`, …, `<test>::open_sim::process`), and
names its stage with `sl_e2e::flavoured(name, flavour)` so that each flavour
keeps its own artifacts. Four cold runs are a minute or more of the tier's
time, so add such a test where the flavours differ in what it checks. A stage
that sets its own backends (`StageBuilder::backends`, `vulkan_validation`)
stays a plain `#[test]`. Filter on a test's name followed by `::`, as
`test(/::the_about_window_names_the_simulator::/)`, never anchored with `$`.

`run` starts a fresh fake grid per backend (in process, then process — or
what `SL_E2E_BACKEND` says; under `#[stage_test]` the test's backend, skipped
where `SL_E2E_BACKEND` leaves it out), an account `Stage <label>` per viewer,
waits until every viewer has logged in and gone quiet, runs the body, and always
tears down: every viewer logs out, and a session left on the grid fails the
test. A body still running after 30 minutes is cancelled and fails the
test; the `live` nextest profile kills no test, so this is a live run's only
limit on a body. Artifacts and each viewer's log land under
`target/e2e/<test>/`.
`SL_E2E_WATCH=1` opens each viewer process's `--watch` window, so a person
can follow a run. It needs `SL_E2E_BACKEND=process`, since an in-process
viewer is stepped by its host, not by winit. The window shows the frame only,
not the synthetic pointer.

What a test may say about its stage:

- `region(RegionConfig)` — the regions (a fixed `region_id`, a
  `simulator_version`, a `Scenario` seeding the account's inventory through
  `setup_for_agent`); `start_position`; `configure_grid` for the rest;
- `estate_manager(label)`, `skin(id)` (as `--skin`) and `web_media()`;
- `login_screen(label)` — that viewer starts on its login screen, as one
  started without credentials does: the body types in what
  `stage.login_details(label)` answers and waits with `stage.arrive(label)`.
  `log_in_again(label)` brings such a viewer back to its screen without
  waiting for it. Every stage viewer keeps its secrets (a remembered
  password) in an in-memory store, never the keychain. In process the store
  outlives each session; a process viewer's (`--secret-store memory`) ends
  with its process;
- `slurl(url)` — every viewer is started to open that Second Life URL, as the
  desktop starts one for a clicked link, and logs in there;
- `held_login(label)` — that viewer logs in with its credentials, but the
  grid holds the login (its terms, a critical message) for the body to answer
  in the viewer's windows, so the stage does not wait for it: the body
  answers and waits with `stage.arrive(label)`;
- `needs(Need::…)` — grid control, content, a dictated grid — so a test
  that cannot run on a grid skips there instead of failing.

Through the stage a test also reaches the grid's side: `stage.agent(label)`
(a session to script an IM or an object update with `with_sim` /
`with_world`, and the events the viewer sent), `stage.grid()` (teleport or
walk an agent over a border), `mark` / `wait_marker`, and `relog(label)` —
or its two halves, `log_out_viewer(label)` and `log_in_again(label)`, when
something has to happen while the account is away (a line said in a group
session it has left).

A wait that can only run out is a bug. The fake grid answers over loopback
at once or, imitating a grid that does not answer, never, so on it the stage
shortens the viewer's own timeouts for answers that may not come: the
`LogoutReply` (2 s, `--logout-timeout`), a search's first reply (3 s,
`--search-answer-timeout`), and a prim's contents listing where a stage asks
for it (`fake_task_inventory_reply_grace`). A live grid keeps the viewer's
defaults. A body waits for the answer itself rather than a time: the
viewer's event log has the grid's update of an object after a cursor taken
before the change, the fake grid's `events()` has what the viewer sent, and
`FakeAgent::draw_distance` says the grid has heard a new draw distance and
acted on it.

`SL_E2E_GRID=opensim|aditi` runs the same tests against a live grid with the
accounts of its credentials file, under nextest's `live` profile (which
never kills a test — a killed test strands its avatars). Tests that need the
fake grid skip there, saying why. Aditi logins share one cooldown with every
other unattended harness. Under `live` the tests run one at a time, since
they share the grid's few avatars.

The profiles `live-opensim` and `live-aditi`, for the grid `SL_E2E_GRID`
names, let them run side by side. Each test claims as many avatars of the
grid's account pool as it has viewers from rationd, the machine's resource
broker, through the nextest fork that asks it for a grant per test. The
stage then logs in as the avatars rationd assigned, which it reads from
`RATION_UNITS`. Without rationd these profiles run like `live`. A stage
with more viewers than its claim fails and names the claim to add to
`.config/nextest.toml`.

OpenSim's avatars are pooled by type, because a test written for ordinary
residents fails on one that OpenSim's permissions treat as a god: OpenSim
will not mute it, and it may edit anyone's objects. `account:opensim` holds
the ordinary avatars, which every test claims unless it names another type;
`account:opensim-object-free` the one that must own nothing, for a viewer
that rezzes nothing; `account:opensim-estate-owner` and `account:opensim-god`
the estate owner and the grid god. The stage takes the avatars of every pool
it was assigned from, together.

On OpenSim the viewers of a stage start together at a spot picked by the
stage's first avatar (`Grid::default_start`), unless `SL_E2E_START` names
one. Each avatar of the credentials file has its own spot on flat, empty
ground, at least 89 m from the next: `primary`'s is the centre of
`Default Region`, as before, and the others lie in that region's flat west
and on the plateau of `Northeast Region`. Two tests running at once never
share an avatar, so they start apart, out of each other's chat and shout
range and clear of each other's prims. A test that claims every avatar
starts at the centre on `primary`.

```sh
cargo nextest run --release -p sl-client-bevy-viewer --test e2e \
  -E 'test(/^windows::/)'
SL_E2E_GRID=opensim cargo nextest run --release --profile live \
  -p sl-client-bevy-viewer --test e2e -E 'test(/^pilot::/)'
SL_E2E_GRID=opensim cargo nextest run --release --profile live-opensim \
  -p sl-client-bevy-viewer --test e2e
```

Stage viewers run without the Khronos Vulkan validation layer, which wgpu
would load in every dev-profile build: `.cargo/config.toml` sets
`WGPU_VALIDATION=0`, because under the layer each frame took six times as long
and the stage waits in frames. wgpu's own validation stays on. One test,
`validation::test::the_catalogue_scene_passes_the_vulkan_validation_layer`,
asks for the layer with `StageBuilder::vulkan_validation()` (process backend
only) and fails on any `VALIDATION` report in its viewer's log; the layer's
`PERFORMANCE` advice is logged and fails nothing. The stage sets
`WGPU_DEBUG=1` as well: a release build has no debug assertions, and without
that flag wgpu installs no debug messenger, so the layer prints its own
reports, errors only, straight to stdout. The stage reads that form too. Set
`WGPU_VALIDATION=1` (and `WGPU_DEBUG=1` in a release build) to run anything
else under the layer.

The cheaper tiers speak the same locators: `sl_viewer_automation::in_app`
drives a fixture `App` by hand-stepped frames with the same engine, so a
fixture test's click is strict and actionable too.

## `sl-viewer-ctl`: the driver from a shell

```sh
# A headless viewer on the local OpenSim, held until Ctrl-C.
sl-viewer-ctl launch --credentials credentials.toml --grid localhost --watch

# Or a fresh fake grid and two viewers from a stage file.
sl-viewer-ctl stage two-viewers.toml

# Then, in another shell (the one socket that answers is found by itself):
sl-viewer-ctl tree 'window[test_id=floater:inventory]' --depth 2
sl-viewer-ctl open build-tools
sl-viewer-ctl click 'window[test_id=floater:build] >> radio[name_key=build-tool-move]'
sl-viewer-ctl world touch 'object[name=Door]'
sl-viewer-ctl world ground-double-click 'Next Door' 20,128
sl-viewer-ctl press w --hold 60
sl-viewer-ctl wait 'window[test_id=floater:about]' --for visible
sl-viewer-ctl agent --json
sl-viewer-ctl screenshot frame.png --outline 'button[name_key=build-apply]'
sl-viewer-ctl events --follow --stream command
```

A stage file names a scenario and the viewers:

```toml
scenario = "catalogue"
capture_size = "1280x720"

[[viewer]]
label = "alice"
watch = true

[[viewer]]
label = "bob"
web_media = true
```

Every verb is one driver call and prints text, or JSON with `--json`;
`attach` runs verbs line by line over one connection. `--timeout` sets how
long an action or a wait waits, `--artifacts DIR` keeps a failure's
screenshot, tree and events.

## Gotchas

- **A chord goes to the focus.** After a `fill`, the field has the focus and
  `Ctrl+T` is the field's; open a window with `open_floater` instead.
- **Two windows of one kind open in one place**: the later covers the
  earlier, and an action on a covered node waits for it to be uncovered.
  Drive a window while it is on top, or close the one above.
- **A virtual list's pooled rows count**: an unbound row is a hidden,
  unnamed `listitem`, so name the row you want.
- **The inventory window pages a folder when it is opened**, and its search
  asks for every folder it has not paged; find an item by searching for it.
- **The fake grid runs no physics**: an avatar stands where it is placed, a
  teleport below the ground lands on it, and a walk over a border is
  scripted (`FakeGrid::cross_agent`).
- **A settings file is written in the viewer's own time** — the one thing a
  test polls rather than waits for in the viewer.
