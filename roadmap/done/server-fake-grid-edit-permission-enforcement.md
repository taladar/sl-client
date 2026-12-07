---
id: server-fake-grid-edit-permission-enforcement
title: Fake grid — refuse edits the editor may not make, as each grid refuses them
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-object-edit]
---

Context: [context/server.md](../context/server.md).

## What

Any session can edit any prim today. Enforce modify / move / copy rights with
each grid's refusal shape (silence, corrective update, alert).

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured (2026-10-10)

[[gridspec-object-edit]] measured it with the conformance case
`object-edit-stranger` (two avatars, live only today) and wrote it up in
`book/src/gridspec/building.md` § Somebody else's object: what a stranger's
move, turn, resize, shape, flag, material, click action, name, sale, mask,
duplicate, undo, take, delete and return are answered with, with no right
over the object and with the move and the copy bits set for everyone, and
what a copy a stranger makes says of its owner and its masks. The case's
`MEASURED` table is the specification: this task is done when
`object-edit-stranger` runs on `FakeSl` and `FakeOpensim` and is in the
offline list.

Two things to carry over as measured rather than as one would guess: on
OpenSim a stranger's `Undo` **works**, and a refused turn, resize, shape
and flag are answered with nothing at all; on Second Life a stranger's
delete to the Trash and its `ObjectDelete` are refused in silence while a
take and a return are refused with `NoPermsNoRemoval`.

The deed leg needs groups. When this was written the fake grid had none, so
every group set is a no-op and every deed is refused, which is the measured
answer for a group the agent is not in. The fake grid holds groups now
([[server-fake-grid-groups]], done 2026-10-15; `sl-fake-grid/src/groups.rs`),
but its object edits do not consult them yet (audit 2026-10-15): a member's
group set and a deed by a member with the power are part of this task.

## Linking (2026-10-11)

[[gridspec-object-link-delink]] added `object-link-stranger` (two avatars,
live only): a stranger's link of an owner's two prims, a link of a prim of
each of two owners from either side and either way round, and a stranger's
delink of an owner's set. Written up in `book/src/gridspec/building.md`
§ Linking § Somebody else's prims; its `MEASURED` table joins
`object-edit-stranger`'s as this task's specification.

## Contents (2026-10-12)

[[gridspec-task-inventory]] added `task-inventory-stranger` (two avatars,
live only): a stranger's listing of an owner's prim over UDP and over the
capability, and its drop, its script, its move and its remove. Written up
in `book/src/gridspec/building.md` § Contents § Somebody else's prim; its
`MEASURED` table joins the two above. Second Life lists the prim to a
stranger with every asset id nil and refuses each write with an alert of
its own (`UnableEditItem`, `NoPermToEdit`, `NoPermToCopyInventory`,
`NoPermissionToEdit`); OpenSim neither lists nor answers.

## Done (2026-12-07)

`sl-fake-grid/src/object_rights.rs` gates every object edit before the edit
handlers see it: OpenSim's `GetObjectPermissions` over the masks
`AggregatePerms` shares out, read off the linkset's root, with group sharing
and the group's manipulate power; refusals per flavour in
`EditPolicy::refusals`. A stranger's duplicate and take of a copy carry the
next owner's masks, the UDP and capability listings hide asset ids from a
non-modifier, contents writes ask for modify, and a member's refused deed is
answered with the record on OpenSim. The three stranger cases joined the
offline list on both flavours. `task-inventory-stranger` now drains the
owner before each write, since a script it started late was read as the
write's answer, and `object_edit::reread` keeps the last update of a short
settle rather than the first, since an owner that had not listened still
held the stranger's previous edit and read the cube as it stood before.
Two fake-grid tests that took a prim they did not own log in as its owner
(`fixtures::catalogue::CATALOGUE_OWNER_ID`).

Left out, as the book's § The fake grid's rights says: OpenSim's estate
owner as a god (the fake conformance grid's primary is its estate owner, as
no live test avatar is), a friend's edit rights
([[server-fake-grid-friend-edit-rights]]) and a parcel owner's return
([[server-fake-grid-object-return]]).
