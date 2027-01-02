---
id: viewer-world-reset-folds-old-region-updates-after-purge
title: Updates from the old region may be folded after a teleport's purge
topic: viewer
status: bugs
origin: reading the code for viewer-world-map-tracked-friend-stuck-at-selection (2027-01-02)
refs: [viewer-world-map-tracked-friend-stuck-at-selection, viewer-teleport-never-resets-the-world, viewer-audit-world-reset-purge-completeness]
---

Context: [context/viewer.md](../context/viewer.md).

## Status of this note

Read from the code only. It has **not been reproduced**, and no symptom is known
to come from it.

## The suspicion

A distant teleport empties the world-scoped stores in
`WorldResetSystems::Purge` (`sl-viewer-world-api/src/world_scoped.rs`), in the
frame whose `SlEvent` batch holds the `RegionChanged` with `world_reset`. The
purge comes before the systems that fold the events into the world:
`update_objects`, `update_avatar_objects` and `update_coarse_avatars`. Each of
those then reads the whole batch, from its start.

If the batch holds updates from the old region **before** the `RegionChanged`,
they are folded into the stores that were just emptied. That would leave objects
or avatars of the departed region behind, and nothing purges them again until
the next distant teleport. A long frame makes such a batch more likely, and a
teleport is where long frames happen.

## How to find out

A unit test with one batch of an old-region `ObjectAdded`, then `RegionChanged`
with `world_reset: true`, run through the purge and the folds. The same for a
`CoarseLocationUpdate`. Afterwards the stores should hold nothing of the old
region. Check also whether something later in the session's event stream removes
such objects, which would make this harmless.

## If it is real

The folds should skip what comes before the last resetting `RegionChanged` of
the batch, decided in one place and not in each fold. The own avatar and its
attachments cross with the agent and are kept by the purge, so their updates
must not be skipped along with the rest.
