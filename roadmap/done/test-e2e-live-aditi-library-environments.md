---
id: test-e2e-live-aditi-library-environments
title: Live end-to-end test of library environment presets by name
topic: test
status: done
origin: split out of test-e2e-sweep-live-grid (2026-12-16)
refs: [test-e2e-sweep-live-grid, viewer-environment-settings-index,
  viewer-rlv-environment-commands]
---

Context: [context/automation.md](../context/automation.md).

[[viewer-environment-settings-index]] made `@setenv_preset:<name>` and
`@setenv_daycycle:<name>` resolve against the Library's `Environments` folder,
the first searching its skies and the second its day cycles, so one name can
mean two assets. No grid session drove it: OpenSim's library has no such
folder, and aditi's has.

## What aditi's Library holds (2026-12-16)

Read from the viewer's library cache after a stage login. `Environments` sits
directly under the Library root, with `Skies` (named sub-folders per author,
then loose skies), `Days`, `Water`, `Textures` and `PBR` below it. The sweep's
premise was wrong in one point: there is a `Sunrise` **sky** but no `Sunrise`
**day cycle** (only authors' "… Sunrise" skies). `Default`, though, is a sky,
a day cycle and a water, three assets of one name, which is the case the
index exists for.

The RLVa console reports a command lower-cased (`INFO:
@setenv_preset:sunrise=force`), as the reference parses it.

## Work

- The automation's `environment` probe names the local layer's tracks: the
  day cycle, the fixed sky and the fixed water in force over the shared
  environment, each with its settings' name and the asset it was loaded from
  (`EnvironmentReadout::local`, `LocalLayerReadout`). A sky and a day cycle
  of one name are told apart by their assets, which nothing read before.
  `sl-viewer-ctl environment` prints a `local` line per track.
- `tests/e2e/rlv.rs`,
  `library_presets_resolve_by_name_within_their_own_kind` (needs
  `Need::SecondLife`): the RLVa console runs `@setenv_preset:Sunrise=force`
  until the library is indexed and it is accepted, and the local sky is
  pinned from an asset; `@setenv_daycycle:Sunrise=force` is refused (`bad
  option`) and leaves the sky alone; `@setenv_daycycle:Default=force`
  installs a day cycle and drops the pinned sky; `@setenv_preset:Default=force`
  pins a sky over it from another asset, the cycle staying; Use Shared
  Environment empties the local layer.
- Unit tests: the readout's JSON round trip with and without a local layer,
  the viewer's probe naming a day cycle and then a sky of the same name by
  their assets, and `sl-viewer-ctl environment` printing the tracks.

## Runs

- aditi: both backends passed (in-process 64 s, process 65 s). A first run
  expected the console's echo as typed and a `Sunrise` day cycle, and failed
  on both; the library cache it left is what the section above was read from.
- OpenSim and the fake grid skip it (`Need::SecondLife`).
