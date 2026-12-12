---
id: viewer-sound-wav-class-items
title: Play an inventory sound whose asset class is snd_wav (17)
topic: viewer
status: ideas
origin: test-assets-remaining-class-audit (2026-12-12)
refs: [test-assets-remaining-class-audit]
---

Context: [context/viewer.md](../context/viewer.md).

## What

Second Life's `NewFileAgentInventory` takes `snd_wav` as a sound and files
Ogg Vorbis sent as one under **asset class 17** (`AT_SOUND_WAV`) with
inventory class sound (aditi, upload-http `snd_wav_ogg`, 2026-12-12). The
reference never makes one, but another client can, so such an item can reach
our inventory.

Our inventory offers *Play* by inventory class, which such an item has, but
`sl-viewer-platform`'s `SoundCache` always fetches as `AssetType::Sound`
(`sound_id=` over `ViewerAsset`), and Second Life keeps an asset under its
class: the same id under another class's key is not found
(`book/src/gridspec/assets.md` § What is not there). So playing one would
most likely fail on Second Life. OpenSim serves an id under any key, and
files the same upload as class 1 anyway.

The reference does not play one either (its sound bridge is for `AT_SOUND`
only), so this is a choice, not parity.

## To find out

- Whether aditi serves the asset as `snd_wav_id` (its proxy answers `503` to
  much; a made item's own asset is the case to try, from the upload-http
  leg).
- Then fetch by the item's own class: `SoundCache` would need the class
  beside the id.

The fixture table already seeds one (`Fixture WAV-Class Sound`), so the fake
grid can hold an offline test of the play path.
