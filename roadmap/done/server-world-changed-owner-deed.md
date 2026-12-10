---
id: server-world-changed-owner-deed
title: Measure and raise CHANGED_OWNER when an object is deeded to a group
topic: server
status: done
origin: server-world-changed-raisers (2026-11-03), left unmeasured
refs: [server-world-changed-raisers, server-fake-grid-edit-permission-enforcement,
  server-fake-grid-money-ledger]
blocked_by: [server-fake-grid-groups]
---

Context: [context/server.md](../context/server.md).

## What

[[server-world-changed-raisers]] measured `changed` for every viewer-side
cause it could reach, except an owner change by a deed to a group: the aditi
test accounts are in no group, so the probe could not deed. A purchase's
`CHANGED_OWNER` is measured (once on Second Life, three times on OpenSim) and
raised on the fake grid since [[server-fake-grid-money-ledger]] (2026-11-06).
A deed has not been measured.

## Scope

- **Measure.** Add a probe (for example `events/changed-deed`) and a runner
  drive that sets the object's group and deeds it (`ObjectGroup`, then
  `ObjectOwner` / the build floater's Deed, as a viewer sends them). The
  probe should record:
  - which bits the object's scripts hear, how many times, and in which prims
    of a linkset;
  - whether `llGetOwner()` is the group key straight after;
  - whether the scripts keep running, reset or lose their permissions.

  Run it on aditi (an avatar needs a group with the deed power; set one up
  and record the setup in the task), YEngine and XEngine (the local
  OpenSim's Groups V2 module).

- **Write it down** in `book/src/gridspec/lsl.md`, in the owner-changes table
  of § `changed`: what a viewer's change raises.

- **Raise it on the fake grid.** The fake grid holds groups
  (`sl-fake-grid/src/groups.rs`), but its object edits do not consult them
  yet. Deeding by a member with the power belongs to
  [[server-fake-grid-edit-permission-enforcement]]. This task builds on
  that, or does the deed leg itself if it gets here first. Raise
  `CHANGED_OWNER` as each grid does, kept in `ImitatedGrid`'s
  `ChangePolicy` where the grids disagree, and hold it with a
  `tests/scripts.rs` case on both flavours.

## Done (2026-12-10)

Measured by a new probe, `events/changed-deed`, on aditi (Mauve), the local
OpenSim under YEngine and XEngine, and both fake flavours. The probe runner got
a `deed` drive: the owner sets prim A's object to the fixtures'
`census_group` (`ObjectGroup`), shares it with the group (the Share box) and
deeds it (`ObjectOwner` with no owner, naming the root alone), as the
reference's General tab does. No new setup was needed: the census group the
primary founded for the `groups` census carries the deed power on both live
grids, and the fake grid holds one from its start.

What it found (`book/src/gridspec/lsl.md` § `changed`: what a viewer's change
raises): setting the group and sharing raise nothing; the deed raises **one**
`CHANGED_OWNER` in each prim of the linkset on every grid, with
`llGetOwner()` already the group; the scripts run on (no `state_entry`, their
globals kept) but lose what the old owner granted them (`llGetPermissions()`
0, `llGetPermissionsKey()` `NULL_KEY`); the last owner reads the deeder. The
grids differ only in the last owner before any change of hands (`NULL_KEY` on
Second Life, the owner on OpenSim), which the fake grid already had right.
Unlike a purchase (three on OpenSim), a deed is one `CHANGED_OWNER` on both,
so no `ChangePolicy` was needed.

Raised now on the fake grid (`object_edits::deed`): the deed takes every prim
of the set, not only the one named, and sets each prim's owner id (which
`llGetOwner` reads), lapses every permission the deeder granted the set's
scripts and raises `CHANGED_OWNER` once in each. Setting the group likewise
takes the whole set now. Held by `tests/scripts.rs`'s
`a_deeded_object_tells_its_scripts` on both flavours.
