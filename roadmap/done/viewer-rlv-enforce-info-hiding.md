---
id: viewer-rlv-enforce-info-hiding
title: RLV — information hiding / anonymisation layer
topic: viewer
status: done
origin: user request (2026-07); split from viewer-rlva-enforcement
blocked_by: [viewer-rlv-restriction-state, viewer-name-tags-decorations, viewer-minimap]
---

Context: [context/viewer.md](../context/viewer.md).

Route the viewer's own display through **one anonymisation filter** so a
restriction hides what it must, everywhere it could leak. This family touches
the viewer's chat overlay, name tags ([[viewer-name-tags-decorations]]) and
mini-map ([[viewer-minimap]]) — every surface that shows a name, a location, or
hover text — consulting [[viewer-rlv-restriction-state]] at a single filter.

The behaviours:

- `@shownames` / `@shownametags` — obfuscate every name, including in chat and
  on the mini-map. The reference has a whole anonymisation layer
  (`RlvUtil::filterNames`) exactly so no display path prints a real name;
- `@showloc` — hide the region / parcel name;
- `@showminimap` / `@showworldmap` — suppress the map surfaces;
- `@showhovertext*` — hide in-world float text;
- `@showself` / `@showselfhead` — hide the user's own avatar.

The point of copying the reference's single-filter shape is that names, location
strings, hover text and map markers all pass through *one* place, so a new
display surface is covered for free. Wire each surface's text through it rather
than special-casing per widget.

Reference (Firestorm, read-only): `rlvhandler.cpp`, `rlvcommon.cpp`
(`RlvUtil::filterNames`), `rlvactions.h`.

## Parity-audit addendum (2026-08-19)

Missing scope found by the audit (the body names only the show* core;
`rlvui.cpp` is the reference filter): `@shownearby`, `@showinv`;
`@viewnote` / `@viewscript` / `@viewtexture` (block opening those
inventory item types); `@viewtransparent` / `@viewwireframe` (block
those render debug modes); the SHOWNAMETAGSDIST distance modifier on
`@shownametags`; and the RLVaEnableLegacyNaming setting's effect on the
anonymisation naming rules.

## Outcome (2026-12-22)

One rule set and one filter, as planned. `sl-rlv` answers what is hidden
(`RlvInfoHiding` from `RlvState::info_hiding`, with `@shownametags`'
distance and its exceptions, `@showhovertext*` per object and place,
`@showself` / `@showselfhead`, `@view*`, About Land's and Region / Estate's
`@showloc` exceptions) and does the text work (`anonym`: the 28 anonym names
hashed off the legacy name, `filter_names`, `filter_location`,
`filter_mentions`). The RLV layer publishes it as `RlvDisplayRules`, and
`sl-viewer-world-api`'s `RlvDisplayFilter` is the one place a surface asks:
`avatar_name` / `avatar_label`, `sender_name`, `region_name` /
`parcel_name`, `heard_chat`, `filter_text`, `hover_text`.

Surfaces through it: name tags (no tag, or an anonymous one with no title,
username, client tag or friend colour), object hover text (world and HUD
apart), nearby chat in the overlay and in Conversations, the typing line,
the radar (`@shownearby` empties it, says why and stops its alerts;
`@shownames` anonymises its rows, drops ages and alerts and refuses its
menu), the mini-map (hidden dots lose their colour, the tooltip, the
region and parcel lines and the profile / IM / friend / set / teleport /
block items), the world map (no region labels, tooltip names or
coordinates; the location reads as hidden), the status bar, the world hover
tooltip (owner anonymised, no position under `@showloc`), the avatar and
attachment pies (Profile, IM, Add to Set and the alias greyed, as
`RLV.CanShowName`), the avatar inspector (not opened), the offer cards
(a nearby hidden sender comes from their anonym), the calling-card card and
the simulator's plain alerts. `@showself` / `@showselfhead` hide the own
body, or its head and the head's attachments, in every camera mode.
`@showminimap`, `@showworldmap`, `@showinv` and `@viewnote` /
`@viewscript` / `@viewtexture` close and refuse their windows through a new
`FloaterOpenVeto` in the floater manager, so every way of opening one is
covered; a refusal raises the reference's `RLVaBlockedViewXxx` notice.
`@showloc` closes About Land and Region / Estate, keeping those the user
owns or manages open as the reference does.

Unit tests cover the rules, the anonym names and the three text filters
(`sl-rlv`), the shared filter, the tag composer, the own-avatar views, the
floater veto and its gated ids, and the greyed pie slices. Not checked
live.

Differences from the plan and from the reference:

- **RLVaEnableLegacyNaming does not touch anonymisation.** The addendum
  misread it: it governs the legacy attachment-point folder names in
  `#RLV`, which were already done. Nothing to do here.
- **No exception for an open IM or profile.** The reference names a nearby
  hidden sender on an offer card when an IM session or the profile with
  them is open (`RlvUIEnabler::hasOpenIM` / `hasOpenProfile`); this viewer
  anonymises them then too.
- **About Land closes once its parcel resolves.** The reference refuses
  the open itself; this viewer learns the parcel's owner only from the
  reply, so a refused window closes as soon as it has it.
- **Nothing to gate yet** for `@viewwireframe` / `@viewtransparent` (the
  rules answer, but there is no wireframe or highlight-transparent mode),
  nor for the reference's teleport history, landmark creation, God Tools,
  voice participant list, secondary inventory windows or bump list. The
  mini-map's *Place Profile* and *World Map* items, which the reference
  greys under `@showloc` / `@showworldmap`, arrive with
  [[viewer-minimap-menu-land-items]].
- Script dialogs and load-URL prompts are left alone, as the reference
  leaves them.
