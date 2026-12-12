---
id: test-assets-gesture-codec
title: Read and write a gesture asset (LLMultiGesture)
topic: test
status: done
origin: asset-class audit while doing viewer-static-asset-library (2026-09-01)
points: 3
refs: [viewer-static-asset-library, viewer-gesture-management-ui]
---

Context: [context/testing.md](../context/testing.md).

[[viewer-static-asset-library]] vendored 76 Linden `.gesture` assets and
the viewer now serves them from disk — but nothing in the workspace can
*read* one. `AssetType::Gesture` appears only as an inventory-item class
and a group-notice icon; there is no parser and no writer, which is why
the vendored-content test can check no more than "the first line is `2`".

The format is `LLMultiGesture::deserialize`
(`indra/llcharacter/llmultigesture.cpp`): a version line, the trigger key
and modifier mask, the trigger string, the replacement string, then a
counted list of steps — `animation` (play/stop, name, asset id), `sound`,
`chat`, `wait` (time and/or "wait for animations") — and a trailing NUL.
It is line-oriented like the wearable format, so it belongs beside
`sl_avatar::WearableAsset` in shape if not in crate.

Wanted:

- a decoder producing a typed `Gesture { key, mask, trigger, replacement,
  steps }`, tested against the vendored library — 76 real assets is an
  unusually good corpus, and the vendored-content test should be upgraded
  from "starts with 2" to "parses" once it exists;
- an encoder, so `sl-test-assets` can write a fixture gesture whose steps
  a test chose;
- the fixture itself: a gesture that plays the chest-twist animation and
  says a known line, so the gesture path has an end-to-end oracle.

This unblocks [[viewer-gesture-management-ui]], which cannot list a
gesture's steps without reading one.

Acceptance: every vendored `.gesture` parses; a written gesture round
trips; the vendored-content test asserts parsing rather than a version
line.

Audit 2026-10-15: still no decoder or encoder anywhere. One more consumer
to switch over: `sl-test-assets/src/inventory.rs` hand-writes the seeded
inventory's gesture (`gesture_body`) and exempts it from the
"every body decodes as its declared class" test for want of a decoder. The
vendored-content test is now
`sl-viewer-world-avatar/tests/vendored_static_assets.rs`.

## Done (2026-12-12)

- `sl_wire::GestureAsset` (`sl-wire/src/gesture.rs`) reads and writes the
  body, beside the landmark codec: `GestureKey` (`NONE` = `KEY_NONE`), the
  four `GestureStep`s, `AnimationStepFlags` and `WaitStepFlags` with unknown
  bits kept. It reads up to the first NUL and takes a body without one, drops
  an animation name's trailing `\r` as the reference does, and writes the
  trailing NUL. `WireError` gains `UnsupportedGestureVersion`,
  `UnknownGestureStep`, `TruncatedGesture` and `UnencodableGestureText` (a
  line break, a NUL, or more than the 511 bytes the reference reads of a
  line).
- All 76 vendored gestures parse and re-encode byte for byte
  (`every_gesture_parses_and_re_encodes_verbatim` replaces the version-line
  check). Second Life's default `/hey` gesture decodes, and re-encodes with
  only its `\r` gone.
- The seeded `Fixture Gesture` is now `fixture_gesture(trigger)`, written by
  the encoder: it starts the fixture animation (the chest twist, by its
  fixture id) and says `FIXTURE_GESTURE_LINE`. The old hand-written body was
  malformed (step type `Chat` where the reference reads a number) and is
  gone, with `UNDECODED_CLASS`. The fixture table now decodes every class.
- The book's appearance chapter, § Gestures, describes the format.
- `sl-conformance`'s `notecards_gestures` keeps its own literal body
  (`gesture_body`, the same bytes the encoder writes), as switching it would
  mean threading an encode error through the census.
