---
id: viewer-skin-ui-sounds-never-read
title: A skin's UI-sound overrides are never read — the query looks on the wrong entity
topic: viewer
status: done
origin: found while working viewer-perf-pipeline-overlay-text-churn (2026-12-04)
refs: [viewer-perf-pipeline-overlay-text-churn]
---

Context: [context/viewer.md](../context/viewer.md).

`sl-viewer-ui-sounds/src/ui_sounds.rs` reads a skin's `-sk-uisnd-<key>`
overrides through `Query<&SkinUiSounds, With<UiRoot>>` in three systems
(`prefetch_ui_sounds` and the two after it). bevy_flair writes `SkinUiSounds`
onto the styled `:root` node, which carries the `UiRootNode` marker. `UiRoot` is
the *resource* naming that node, and in Bevy 0.20 a resource lives on an entity
of its own, so `With<UiRoot>` matches that entity, which has no `SkinUiSounds`.
`skin.single()` is therefore always `Err`, and every UI sound falls through to
the settings value or the reference default.

No shipped skin sets an `-sk-uisnd-*` property today, so nothing audible has
changed yet. A skin author who adds one would hear no difference.

The same mistake parented the F3 pipeline overlay to the resource's entity; that
one was fixed in `viewer-perf-pipeline-overlay-text-churn`.

## Fix

Query `With<UiRootNode>` instead (or read the entity from `Res<UiRoot>`), and
add a test that puts a `SkinUiSounds` on the root node and checks `resolve` sees
it. Worth a sweep for other `With<UiRoot>` filters at the same time.

## Resolution (2026-12-05)

The three systems now take a `RootSkinUiSounds` system param, which reads
`SkinUiSounds` off the entity `Res<UiRoot>` names, so the lookup lives in one
place. The sweep found no other `With<UiRoot>` filter in the workspace.
Two unit tests cover it. The first puts a skin override on the root node and
checks that the systems' resolution returns it while an unset sound still
falls back to the default. It fails against the old filter, which was checked.
The second checks that an app with no UI root resolves every sound to its
default.
