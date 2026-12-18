---
id: viewer-about-land-objects-return
title: About Land — object return, editable autoreturn & small option gaps
topic: viewer
status: done
origin: Firestorm full-parity audit (2026-08-19)
refs: [viewer-parcel-options-general, viewer-parcel-options-access-media,
  viewer-about-land-options-tab]
---

Context: [context/viewer.md](../context/viewer.md).

The reference About Land Objects tab acts on parcel objects: Return per
class (owner/group/other, with live counts), Return per selected owner
from the object-owners list, Show (select/beacon) per class, and an
editable autoreturn ("clean other time") minutes field. Our Objects tab
(`sl-viewer-places/src/about_land.rs`) renders the counts and the
owners table but the only action is `RefreshOwners`, and autoreturn is a
read-only value node. The write paths exist in `sl-proto/src/command.rs`:
`ReturnParcelObjects`, `SelectParcelObjects` / `DisableParcelObjects`, and
`SetParcelOtherCleanTime`. `ReturnParcelObjects` and `DisableParcelObjects`
are already sent by the Top Objects floater
(`sl-viewer-places/src/top_objects.rs`), the pattern to follow; About Land
sends none of them.

Also fold in two small reference gaps whose write paths already exist:
the Access tab's "Sell passes to" Anyone/Group combo (a flag combination
of USE_ACCESS_GROUP + USE_PASS_LIST, see `llfloaterland.cpp`
onCommitGroupCheck) and the Firestorm Options-tab "Teleport" button that
teleports the agent to the parcel's landing point (trivial; teleport
command exists).

Reference (Firestorm, read-only): `indra/newview/llfloaterland.cpp`
(LLPanelLandObjects, LLPanelLandAccess),
`indra/newview/skins/default/xui/en/floater_about_land.xml`.

## Done (2026-12-18)

The Objects tab has Show and Return… per class, Return objects… for the
owner picked in the owner list (double-click opens the owner's profile) and
an editable autoreturn field; the Access tab has "Sell passes to", the
Options tab Teleport. Each control is gated as the reference gates it
(`isParcelModifiableByAgent` with the three `LAND_RETURN_*` group powers,
and a god let through everywhere).
Show's highlight is kept apart from the edit selection
(`SelectionSet::highlighted`) and drawn whether or not the Build tool is
open, as `ForceObjectSelect` is in the reference; automation reads it as
`Probe::Highlights`. `SelectParcelObjects` now names owners, as its
`ReturnIDs` are on the wire.

Found on the way: About Land bound the agent's cached parcel record and
never asked again, so its counts were the ones at login; it now asks on
open, as the reference does. The fake grid counted no prims in a parcel
record and highlighted every object whatever the class; it now counts them
when it answers and highlights by the return's class rule.

The stage `land_objects` (fake grid and the local OpenSim's
`East Region`) shows, sets the autoreturn time and returns; both backends
passed on both.
