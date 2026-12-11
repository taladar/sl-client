---
id: server-fake-grid-object-media-region
title: Fake grid — region-wide object media with version bumps and propagation
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey, gridspec-object-media]
---

Context: [context/server.md](../context/server.md).

## What

ObjectMedia lives per session today; make it region state, bump `MediaURL`,
re-stream to others, refuse per permission.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured (2026-10-12)

[[gridspec-object-media]] measured it; `book/src/gridspec/media.md` § Media on
a prim is the model, and the case `object-media` holds a run to 187 answers.
To do here:

- media as region state on the object, a version `x-mv:<10 digits>/<agent>`
  naming the last sender, in the object's `MediaURL` and sent to every
  session in a full update;
- the face's media flag set and cleared as each grid does, and a `GET` that
  states no media for a face without it;
- each flavour's refusals: Second Life's `200` with an `error` map and its
  `404`s, OpenSim's `400`s, the permission and whitelist rows, and
  OpenSim's quirks (a stranger's `UPDATE` versioned and announced, a short
  `UPDATE` half applied) as rows in `imitates.rs`;
- add `FakeSl` and `FakeOpensim` to the case's grids and to
  `sl-conformance/tests/offline.rs`;
- an `e2e` test on each flavour that the viewer refetches when another
  session navigates.

## From server-world-changed-raisers (2026-11-03)

A viewer's `ObjectMedia` set or clear raises `CHANGED_MEDIA` in the prim's
scripts on both grids (`events/changed-edits`); the fake grid raises it from the
session's `ServerEvent::ObjectMediaSet` (`object_edits.rs`). Keep it when the
media becomes region state.

## From server-lsl-lib-prim-state (2026-11-04)

`llSetPrimMediaParams`, `llClearPrimMedia` and their link variants keep a
prim's face media in its `ScriptedPrim` store (`sl_fake_grid::prim_state`),
where only scripts read it. Once media is region state, have
`prim_state::write` set it there (bumping `MediaURL`), and the reads take it
from there.

## Done (2026-12-11)

**Region state.** `sl_fake_grid::object_media` keeps a prim's media as a
`Media` component in the scene store (`PrimMedia`, a `FaceMedia` a face,
whose two addresses are kept as text, since both grids keep an address that
is no URL). The session store (`SimSession::set_object_media`,
`ObjectMediaState`, `ServerEvent::ObjectMediaSet` / `ObjectMediaNavigated`)
is gone: `SimCaps` reads a call into
`CapsDispatch::ObjectMedia(ObjectMediaCall)`, telling its faults apart
(`ObjectMediaFault`), and writes the driver's `ObjectMediaAnswer`.
`caps_endpoint::object_media_call` answers it against the region, sends a
taken call's prim in full to this viewer and to every other session
(`RegionChange::Updated`), and raises `CHANGED_MEDIA`;
`FakeAgent::object_media` runs the same call from a test.

**Per grid.** `MediaPolicy` (`ImitatedGrid::media_policy`) holds every cell
where aditi and OpenSim differ: `MediaAnswers` (error maps and `404`s, or
`400`s), `UnsetVersion`, the stated empty whitelist, `UpdateFlags`, OpenSim's
`GET` forgetting a list with no face flagged, `ShortUpdate`
(OpenSim writes the faces it reaches and answers `400`), `StrangerUpdate`
(OpenSim versions and announces it), `EmptyNavigation`,
`SchemelessNavigation`, the owner's navigation, the empty enabled whitelist,
and Second Life's dropping a cleared face's record and lending an empty one
when the flag comes back.

**`ObjectImage`.** Its `MediaURL` is no longer heard (OpenSim's handler drops
it too). A texture entry that changes nothing tells nobody. One that changes
the faces goes to everybody as a terse update carrying it: the new
`SimSession::send_textured_terse_update` and `RegionChange::Retextured`, sent
in full where a tick batches it.

**Scripts.** `prim_state::read` takes `PRIM_MEDIA` and `has_media_list` from
the region. `write` calls `object_media::write_scripted`, which writes each
changed face as OpenSim's `SetMediaEntry` does: the flag follows the record,
and the version moves naming nobody. `prim_state::sides` is the face count,
sculpt included. Fixture media (`RegionFixture::media`, now a record list per
object) is seeded with the faces' flags and a version.
`ObjectStore`'s clone keeps the component; without it a region started from
a fixture lost its media.

Held: `object-media` runs on `FakeSl` and `FakeOpensim` (`OFFLINE_CASES`,
`offline.rs`), held to all 187 measured answers. `object_media`'s unit tests
cover each flavour's update, short and stranger's update, navigation,
cleared flag, script write and seeded copy. The end-to-end test `prim_media`
covers each flavour: two viewers list a screen's face in Nearby Media,
Beta's session navigates it, and both list the new address. Book:
`gridspec/media.md` § The fake grid, `comms/caps.md` § MOAP, and the
`llSetPrimMediaParams` row in `gridspec/lsl.md`.
