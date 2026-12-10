---
id: gridspec-object-crossing-aditi
title: Measure an unworn object crossing a region border on aditi
topic: gridspec
status: blocked
origin: server-world-changed-object-crossing (2026-12-10), aditi leg not run
refs: [server-world-changed-object-crossing]
blocked_by: [gridspec-aditi-test-land]
---

Context: [context/gridspec.md](../context/gridspec.md).

## Known already

`events/changed-crossing` (in `sl-lsl-runtime/probes`) was run on the local
OpenSim under YEngine and XEngine on 2026-12-10
([[server-world-changed-object-crossing]], `book/src/gridspec/lsl.md`
§ `changed`), but not on aditi. It needs a parcel where our avatars may rez
and run scripts, beside a region border whose far side lets objects enter and
run scripts too. No such spot was found on 2026-12-10:

- the Morris quad's other regions refused our teleports (Bonifacio, Dore) or
  stop scripts (Ahern);
- the Morris sandbox lets no object enter from outside;
- an `sl-repl --start` to Bonifacio or Dore lands in Mauve instead.

The fake grid's Second Life flavour therefore follows the reference's
documented behaviour (`ImitatedGrid::object_crossing_policy`): `llSetPos`,
an edit move and physics cross, `llSetRegionPos` reaches 10 m into the
neighbour, and every prim hears `CHANGED_REGION` with no `CHANGED_TELEPORT`.
Only a ridden vehicle's `llSetPos` crossing has been measured there
(`book/src/gridspec/teleport.md` § A seated crossing).

## Discover

Run `sl-conformance run --grid aditi --probe events/changed-crossing
lsl-probes` from a build spot by a border, once
[[gridspec-aditi-test-land]] gives us one (or a public spot turns up). The
probe picks the nearest edge with a neighbour itself.

## Document

The Second Life column of the crossing rows in `book/src/gridspec/lsl.md`
§ `changed`, with "not measured" dropped.

## Fake grid

Correct `ObjectCrossingPolicy` for `ImitatedGrid::SecondLife` if aditi
differs, and the `an_object_crosses_into_the_next_region` test in
`sl-fake-grid/tests/scripts.rs`.

## Viewer

Not applicable.
