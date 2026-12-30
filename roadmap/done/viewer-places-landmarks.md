---
id: viewer-places-landmarks
title: Places floater — landmarks, create landmark, teleport history
topic: viewer
status: done
origin: Vintage-parity coverage audit (2026-07-22)
blocked_by: [viewer-ui-widget-scaffold, viewer-inventory-folder-tree]
refs: [viewer-about-landmark-floater, viewer-world-map-floater, viewer-slurl-parse-dispatch]
---

Context: [context/viewer.md](../context/viewer.md).

The Places floater — the landmark-centred navigation hub:

- **My Landmarks**: the inventory Landmarks branch (+ Favorites folder) as a
  dedicated tree with teleport-on-double-click, and the landmark actions
  (teleport, show on map, rename, delete, move between folders).
- **Create landmark**: the "Landmark This Place" flow — create the landmark
  asset for the current position (`CreateLandmarkForEvent` / inventory
  create path), pick folder + name inline. Also "Set Home to Here"
  (`SetStartLocationRequest`), which the reference keeps nearby.
- **Teleport history**: the session's (and persisted recent) teleport
  destinations with timestamps, teleport-back and show-on-map per row.
- A selected entry shows its detail via the About Landmark surface
  ([[viewer-about-landmark-floater]]).

Landmark asset decode (region handle + position from the asset blob) is
required for detail display and map jumps. Audit 2026-10-15: it exists
(`sl_wire::landmark::parse_landmark`, used by the About Landmark floater in
`sl-viewer-places/src/about_landmark.rs`), and `Session::set_start_location`
and `teleport_via_landmark` exist in `sl-proto`; what is missing is the Places
floater itself, Create Landmark, the teleport history and the menu entries.

Reference (Firestorm, read-only): `llpanelplaces`, `llpanellandmarks`,
`llpanelteleporthistory`, `llfloatercreatelandmark`,
`fsfloaterplacedetails`, `fsfloaterteleporthistory`.

Builds on: the inventory model, the teleport command/event surface
(`protocol-10`), the SLURL dispatcher ([[viewer-slurl-parse-dispatch]]).

## Parity-audit addendum (2026-08-19)

The parity audit adds World ▸ **Teleport Home** (`World.TeleportHome`)
— a menu action teleporting the own avatar home;
`teleport_via_landmark(nil)` already exists in
`sl-proto/src/session/methods.rs`, so this is a menu entry over an
existing protocol call, sitting next to the task's "Set Home to Here"
scope.

Scope additions from the parity audit: landmark/place **Copy SLurl**
and **Create Pick** from a place or landmark row (Create Pick jumps
into the
picks editor — picks editing itself exists via viewer-social-profiles;
the from-a-place entry point rides here). Also the teleport-history gear
details (menu_teleport_history_gear.xml family): **Clear Teleport
History**, the timezone choice (UTC / SLT / Local) for history entries,
and the show position / date column toggles.

## Capability (triage 2026-10-04)

"Set Home to Here" should go over [[protocol-cap-home-location]].

Shapes and Firestorm references: `book/src/comms/caps-reference.md`; which grid
grants it: `book/src/gridspec/capabilities.md`.

## From gridspec-landmarks-home (2026-10-19)

The client side is done: `Command::SetStartLocation` takes `HomeLocation` and
reports `Event::HomeLocationAnswered`. A resident on Second Life is refused
almost everywhere — say so from the keyed alert (`HomeLocationLimits`), which
the notification catalogue already renders. "Create landmark" is a
`CreateInventoryItem` of the landmark classes with an empty asset into the
Landmarks folder; the grid writes the body (Second Life to two decimals, no
handle). Measured shapes: `book/src/gridspec/teleport.md` § Home and
landmarks.

## Done (2026-12-30)

- **The Places window** (World ▸ Places) has the tabs Favorites, Landmarks and
  Teleport History over one list, with a filter. A double click teleports,
  after the reference's question. A landmark's menu and the buttons below the
  list have teleport, show on map, About Landmark, Copy SLurl, Create Pick,
  rename, Move to Folder and delete.
- **Landmark This Place** makes the landmark at once and opens the Create
  Landmark window for its name, notes and folder, a new one included. A spot
  that has a landmark, or a parcel that allows none, is refused with the
  reference's notice.
- **Teleport history**: noted at login and after each teleport, kept per avatar
  in `teleport_history.json`, listed by day. Entries can be revisited, shown on
  the map, forgotten one by one or all at once. The time zone and the position
  and date columns are settings (`FSTPHistoryTZ`,
  `FSTeleportHistoryShowPosition`, `FSTeleportHistoryShowDate`). Nothing is
  noted while RLV hides the location.
- **World menu**: Teleport History (Alt+H), Places, Landmark This Place, Set
  Home to Here and Teleport Home (Ctrl+Shift+H), each greyed where the region
  or RLV does not allow it.
- **Create Pick** opens the own profile on its Picks tab with the new pick
  selected.
- **Deliberate differences**: one window for the reference's Places panel and
  its separate history floater; a Move to Folder submenu; delete, and Cancel in
  the Create Landmark window, move the landmark to the Trash without a
  question, as OpenSim deletes only from there; with ten picks already there,
  Create Pick opens the full list rather than being greyed.
- **Bugs found on the way**: on Second Life an item's rename or other update
  was lost when it was moved right after, because the update names the item's
  old folder and AIS3 refuses that once the move has gone through; the update
  no longer names a folder. A window without a close button could not be closed
  by its own feature either (`FloaterOp::CloseNow`). `#Firestorm` could be made
  twice at login: a page of the root asked for before the folder was made, and
  read in the same frame but later, removed it from the inventory again. Whoever
  takes a new folder in now runs after the inventory's own reading
  (`InventoryIngest`).
- A new landmark that is both named and filed in another folder is moved first
  and named once the grid says that it has moved, or after five seconds without
  a word (`LateSaves`). Sent together, the word of the move could arrive last
  and put the old name back into the inventory shown.
- **Elsewhere**: the toolbar buttons wait for the command registry
  ([[viewer-toolbar-customization]]).
- **Tests**: unit tests of the rows, the menus, the history and its file, the
  making of landmarks and picks, and the menu entries; an end-to-end test on
  both fake grid flavours. Not checked on a live grid.
