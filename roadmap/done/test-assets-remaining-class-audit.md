---
id: test-assets-remaining-class-audit
title: Decide what the remaining asset classes are worth
topic: test
status: done
origin: asset-class audit while doing viewer-static-asset-library (2026-09-01)
points: 2
refs: [test-shared-test-assets, test-assets-object-asset-codec, viewer-sound-wav-class-items]
---

Context: [context/testing.md](../context/testing.md).

Done 2026-12-12. Every `AssetType` variant's doc now says whether a fixture
exists and why not where it does not; see "Decisions" below.

## Decisions

Measured by asking Second Life's and OpenSim's `NewFileAgentInventory` for
each class (upload-http's class legs, first request only, aditi and the local
OpenSim, 2026-12-12; OpenSim gives an uploader for every class):

| class | aditi's first answer | decision |
| --- | --- | --- |
| `CallingCard` | `500` | **no**: a calling card has no asset at all; its item names a nil asset id on both grids, and the avatar is the item's creator |
| `ScriptBytecode` | `500`, unknown | **no**: server-side only; no viewer fetches or sends it, `sl-lsl` has no use for it |
| `TextureTga` | `500`, unknown | **no**: vestigial, nothing in the reference reads or writes it |
| `ImageTga` | `500`, unknown | **no**: only the god-only land-auction floater writes one, over the legacy UDP upload |
| `ImageJpeg` | `Upload_InvalidAssetType` | **no**: a postcard's snapshot through `SendPostcard`; upload-http carries its own JPEG |
| `Gltf`, `GltfBin` | `Upload_InvalidAssetType` | **no, for now**: live in the reference (glTF scene objects, sculpt type 6) but gated on `GLTFEnabled`, which Second Life sends `false` and OpenSim not at all |
| `SoundWav` | **taken**, L$ 10 | **yes**: Ogg sent as `snd_wav` becomes an item of asset class 17, inventory class sound (WAV bytes are refused by the verifier); `Fixture WAV-Class Sound` |

The `SoundWav` row overturned the table's earlier reason ("no item ever
names this class"). Whether our viewer can *play* such an item on Second
Life is [[viewer-sound-wav-class-items]].

## What landed

- `sl-proto`'s `AssetType` docs: one fixture statement per variant, and the
  stale `Object` doc (it still said no codec existed) replaced.
- `sl-test-assets`: `Fixture WAV-Class Sound`, decoded as a sound;
  `unsupported_classes` reasons rewritten from the measurements.
- `sl-conformance` upload-http: the seven classes' first requests, and
  `snd_wav` uploads of a WAV and of an Ogg, held on all four grids.
- `sl-proto::sim_new_file`: the Second-Life-flavoured uploader takes
  `snd_wav` as a sound and names `jpeg`, `gltf`, `glbin` as other uploaders'.
- Book: `gridspec/assets.md` class table, `tools/fake-grid.md`.

Auditing every `AssetType` against what the workspace can produce left
five classes with no fixture and no obvious consumer. They are grouped
here rather than given a task each, because the work is mostly *deciding*
whether each is worth anything — and for several the answer is probably
"no, and say so in the enum's doc comment".

- **`TextureTga` (12), `ImageTga` (18), `ImageJpeg` (19)** — pre-JPEG2000
  image classes. The viewer classifies them for a group-notice icon and
  nothing else; every texture path is J2C. Almost certainly vestigial on
  both grids: check whether anything on aditi still serves one, and if
  not, document them as decode-only legacy rather than build fixtures.
- **`ScriptBytecode` (11)** — compiled LSO / Mono bytecode. A viewer never
  decodes it (the *server* runs it); it is only ever an inventory class
  and an upload result. Likely nothing to do beyond confirming
  `sl-lsl` has no reason to want it.
- **`CallingCard` (2)** — a trivial body naming an agent. Cheap to
  synthesise if any test wants one; the question is whether the
  calling-card inventory paths are worth a fixture at all.
- **`Gltf` (58) / `GltfBin` (59)** — the newer whole-document glTF asset
  classes, distinct from `Material` (57), which `sl-material` already
  handles and `sl-test-assets::gltf_material_asset` already writes. Worth
  finding out whether Second Life actually serves these yet, or whether
  the classes are reserved: if they are live, they belong with the mesh
  fixtures; if reserved, say so in the doc comment so the next reader does
  not go looking.

The output of this task is a decision per class, recorded in
`sl-proto`'s `AssetType` doc comments (which are already the workspace's
reference for what each class *is*), plus a fixture only where the answer
is yes.

Acceptance: no `AssetType` variant is left without a one-line statement
of whether a fixture exists, is wanted, or is deliberately not.
