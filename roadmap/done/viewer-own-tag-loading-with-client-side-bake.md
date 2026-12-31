---
id: viewer-own-tag-loading-with-client-side-bake
title: The own name tag says Loading... for good after a client-side bake
topic: viewer
status: done
origin: the live OpenSim tier on the updated local grid (2026-12-31)
refs: [viewer-name-tags-decorations]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

On the local OpenSim the own avatar's name tag still said `Loading...` a minute
after login, with the avatar drawn fully clothed. The region's bake cache held
none of its bakes, so the viewer composited and published them itself.

## Cause

`rez_facts` (`sl-viewer-world-avatar/src/name_tag_rez.rs`) reads the essential
bakes from `AvatarState::baked_textures`, which only an `AvatarAppearance`
message fills. OpenSim sends an avatar's new appearance to the **others** only
(`SendAppearanceToAllOtherAgents`), so the own entry stays empty and the state
stays `MissingParts`. The reference counts the own avatar's locally composited
bakes.

## Fix

`rez_facts` also counts a region as defined where the viewer's own composite
(`OwnLocalBake`) covers it, for the own avatar only. The render cost already
counted it that way.

## Side effect in a test

The two-line tag is tall enough to cover the ground at the end of the drag in
`land_owner::test::a_live_estate_owner_subdivides_and_joins_a_parcel`, which
then failed and left an 8 m × 8 m parcel behind. Every later run failed until
that parcel was joined again.
