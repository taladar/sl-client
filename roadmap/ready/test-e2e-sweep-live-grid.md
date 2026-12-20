---
id: test-e2e-sweep-live-grid
title: End-to-end tests for what only a live grid has
topic: test
status: ready
origin: test-e2e-live-verify-sweep (2026-09-30)
points: 13
refs: [test-e2e-live-verify-sweep, test-e2e-live-grids, test-e2e-live-opensim-top-objects, test-e2e-live-script-control, test-e2e-live-object-buy, test-e2e-live-opensim-telehub, test-e2e-live-gesture-relog, test-e2e-live-rlv-worn-object]
---

Context: [context/automation.md](../context/automation.md).

Checks that need an estate owner, SL-only features, real content or real
failures. Each becomes a stage test that declares what it needs
(`Need::…`) and skips elsewhere, run by hand with
`SL_E2E_GRID=opensim|aditi` under nextest's `live` profile.

OpenSim, as the estate owner:

- [[test-e2e-live-opensim-estate-tab]] took [[viewer-region-options-estate]]'s
  write paths: the estate's flags, the access lists and the messages, and
  [[test-e2e-live-opensim-estate-kick-groups]] the kick, sending home and
  the allowed groups, and [[test-e2e-live-opensim-estate-covenant]] the
  covenant, set from a notecard the owner writes and saves, and its Reset.
- [[test-e2e-live-opensim-estate-owner]] took the terrain and parcel ones:
  [[viewer-region-options-terrain]]'s RAW and bake,
  [[viewer-terrain-edit-brushes]] and [[viewer-terrain-edit-bake-revert]]
  (drag-select, raise, revert to the bake), [[viewer-parcel-join-split]]
  (subdivide and join).
- [[test-e2e-live-prim-floor-ramp]] took
  [[viewer-avatar-ground-from-collision-plane]]'s prim floor and ramp.
- The `api-g*` batches ([[api-g6]] and
  their siblings) — each "not live-tested", most testable on OpenSim with
  XEngine, Groups V2 and a money module.
  [[test-e2e-live-opensim-top-objects]] took [[api-g15]]'s
  `LandStatRequest`: the estate's Top Scripts and Top Colliders, their
  filter and Return Selected, and OpenSim ignoring Disable Selected.
  [[test-e2e-live-script-control]] took [[api-g9]]'s `SetScriptRunning` and
  `ScriptReset`: the script editor's Running toggle and Reset, on both live
  grids. [[test-e2e-live-object-buy]] took [[api-g6]]'s `ObjectBuy` and
  `RequestObjectPropertiesFamily`: a copy and an object's contents bought
  from the pie by one viewer from another.
  [[test-e2e-live-opensim-telehub]] took [[api-g8]]'s telehub methods: the
  Telehub window's Connect, Add Spawn, Remove Spawn and Disconnect, on the
  local OpenSim's `East Region`. [[viewer-about-land-objects-return]] took
  [[api-g7]]'s `ParcelSelectObjects`, `ParcelSetOtherCleanTime` and the
  by-class `ParcelReturnObjects`: About Land's Show, autoreturn field and
  Return… on the owner's objects, in the same region.
  [[test-e2e-live-gesture-relog]] took [[api-g11]]'s `ActivateGestures` and
  `DeactivateGestures`: a gesture made with New Gesture, activated and then
  deactivated from the inventory, each kept by the grid over a relog, on both
  live grids.

aditi:

- [[test-e2e-live-aditi-conference]] took [[viewer-conference-start-ui]]: an
  ad-hoc conference started from the radar, whose peers get the invitation
  and a line crosses.
- [[chat-group-history-server-side]] took the history fetch
  (`a_live_group_tab_draws_recalled_fetched_and_live_lines_apart`).
- [[viewer-seated-region-crossing]] took a scripted vehicle over a border,
  ridden by the viewer itself
  (`a_seated_avatar_rides_its_vehicle_over_a_border`, OpenSim and aditi).
- [[viewer-experience-permission-dialog]] and
  [[protocol-27]]: an experience `ScriptQuestion`. Not on aditi: none of the
  test avatars owns or contributes to an experience.
- [[viewer-inventory-new-wearables]] took a wearable made the reference's way,
  over `AssetUploadRequest` (`a_new_shirt_and_its_copy_are_made_on_second_life`;
  `NewFileAgentInventory` charges L$ 10 for one).
- [[test-e2e-live-aditi-library-environments]] took
  [[viewer-environment-settings-index]]: library presets by name, each
  command searching its own kind (aditi has a Sunrise sky but no Sunrise
  day cycle; Default is both, two assets).
- [[viewer-region-environment-panel]]: the per-track `trackno` path. Not on
  aditi, where the test avatars have no estate powers.
- [[viewer-teleport-never-resets-the-world]] took a distant teleport that
  purges and a neighbour step that keeps
  (`distant_teleports_reset_the_world_and_a_neighbour_keeps_it`).
- [[protocol-7]]: the SL-only capability events.
- [[test-e2e-live-aditi-group-notice]] took [[test-group-notice]]: a notice
  posted from the group profile between two aditi avatars.
- [[test-e2e-live-grids]]: the MFA challenge path, when one is issued.
- [[gridspec-login-refusals]]: a `tos` or `critical` login refusal cannot be
  provoked. When aditi answers a login with one, keep the whole response (the
  `login-refusals` metrics list what a refusal's shape is) and write it into
  `book/src/gridspec/login.md` § Refusals.
- [[test-fake-grid-concurrent-edits]] took what Second Life does when two
  editors rename one prim (`two_residents_befriend_trade_rights_and_contest_
  one_prim`, rezzing in the Morris sandbox): nothing arbitrates, and each
  editor is sent the record its own rename is answered with.

Either grid, from real objects and real failures:

- [[viewer-rlv-command-intake]] and the RLV family:
  [[test-e2e-live-rlv-rezzed-object]] took a rezzed prim's `@version`
  handshake and `@fly=n`, and the expiry pass once it is deleted, and
  [[test-e2e-live-rlv-worn-object]] a prim worn from its pie whose
  `@detach=n` locks it at its point until `@detach=y`, and whose `@fly=n`
  goes when it is taken off.
- [[test-e2e-live-pbr-material]] took [[viewer-p27-1]]'s real PBR content:
  a material the grid stores, picked onto a prim's faces, fetched, decoded
  and drawn from its asset with no override on it.
- [[test-e2e-live-particle-emitters]] took [[viewer-ecs-idiom-audit]]'s
  particle emitters that must not flicker: a scripted stream keeps one cloud
  through a dozen object updates, and a bare `llParticleSystem([])` retires
  it (which it did not, until the object refresh compared the particle
  block).
- [[test-e2e-live-collision-sounds]] took
  [[viewer-perf-custom-static-raycast-index]]'s two colliding physical prims'
  sound: the grid triggers it, and the viewer's own synthesized collision
  sounds, a second one for each impact and one at every bounce, are gone.
- [[viewer-asset-retry-counter-stuck]]: a fetch that fails transiently,
  retries and then succeeds — needs a real 503; watch any aditi run's log for
  `scheduling retry` without a `gave up` for that id.

Not automatable here and left with a person:
[[viewer-audit-audio-mute-and-device]]'s audio hot-plug,
[[viewer-ui-text-ime-verification]] (needs an input method),
[[viewer-automation-accesskit-bridge]]'s Orca pass,
[[viewer-avatar-face-bone-shape-brow-spike]] (blocked on Reset Skeleton),
[[viewer-avatar-state-dump-replay]]'s full capture run,
[[test-firestorm-harness-skin-selection]] and [[test-kick-user]]'s second
concurrent login.
