---
id: server-fake-grid-parcel-access-enforcement
title: Fake grid — enforce parcel access and push ban lines
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey, gridspec-sl-ban-line-trigger]
blocked_by: [gridspec-parcel-access-and-ban-lines,
  server-fake-grid-parcel-on-movement, server-world-agent-movement]
---

Context: [context/server.md](../context/server.md).

## What

A banned agent walks in today. Enforce access, push ban lines with the negative
sequence ids, eject as each grid ejects.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured (2026-10-05)

`book/src/gridspec/land.md` § At the parcel's edge and § The ban line, by
`parcel-ban-enforcement` (OpenSim) and `parcel-ban-line` (aditi). The OpenSim
flavour is fully specified there: who is exempt, the two alert texts, the
push under `-30000` / `-40000` on movement near the parcel, the avatar put
back outside, a teleport that lands and is then moved, a ban that bites only
once the avatar moves. The Second Life flavour has the refusal
(`NOTIFY: Cannot enter parcel: …`), the walking avatar stopped at the line and
the flying one lifted over it, and (since 2026-10-28,
[[gridspec-sl-ban-line-trigger]]) when it pushes the line: by the agent's
camera, every 0.53 s while part of the parcel's 50 m column is in the
camera's view within about 20 m, whatever the avatar does — § What makes
Second Life push it. The fake grid keeps the camera's centre from
`AgentUpdate` (`driver.rs`, `camera_at`) but not its look axis, which the
Second Life flavour needs as well, for a view test (a half-angle of 30–45° to
the side) and a 0.53 s tick, and must not push on the avatar's movement as the
OpenSim flavour does. A ban proper waits on land.
`parcel-ban-enforcement` is the case to add to the offline list once this is
built.

## Done (2026-12-08)

`sl_fake_grid::parcel_access`, each divergence a row of
`imitates::AccessPolicy`; the book's `gridspec/land.md` § The fake grid's
edge describes it. Who is kept out is OpenSim's rule on both flavours. The
Second Life flavour stops a walk at a wall in the controller and lifts a
flight over a list's 50 m top at 20 m/s (a ban, 5000 m high, lifts nobody),
alerts once a contact with the named notification and pushes the line by the
camera's view (half-angle taken as 40°, held to the `ban-line-trigger` table
by a unit test). The OpenSim flavour ports `EnforceBans`,
`GetNearestAllowedPosition` and `SendOutNearestBanLine`.
`parcel-ban-enforcement` runs offline on `FakeOpensim` (Second Life's side
needs land the test avatars hold) and `parcel-ban-line` on both, in the new
`Fake Region Closed` (`fixtures::closed_parcel`), walked by the secondary
since the fake primary is an estate manager. Not enforced: a parcel's payment
and age restrictions (the fake accounts hold both). An avatar already inside
a closed parcel on Second Life is put out as on OpenSim, which is
unmeasured. `ban-line-trigger` stays live only.
