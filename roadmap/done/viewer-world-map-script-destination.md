---
id: viewer-world-map-script-destination
title: Script-requested map destination (llMapDestination)
topic: viewer
status: done
origin: script-interface survey (2026-07-23)
blocked_by: [viewer-world-map-floater, viewer-beacons-beam-render]
refs: [viewer-world-map-tracking-teleport]
---

Context: [context/viewer.md](../context/viewer.md).

`llMapDestination` sends `ScriptTeleportRequest`: a script asks the
viewer to open the world map at a named region + local coordinates —
the mechanism behind teleport boards, vendor "visit the main store"
buttons, and hunt hint-givers. `sl-proto` decodes it
(`Event::ScriptTeleport`) but nothing consumes it.

Scope:

- On `Event::ScriptTeleport`, open the world-map floater centred on the
  named region/position and set a tracking marker there (the same
  track-and-teleport state the map's own click-tracking uses).
- Show the in-world tracking beacon/arrow toward the destination.
- Follow the reference's rate limiting (repeated requests replace the
  current track rather than stacking).

Reference (Firestorm, read-only): `process_script_teleport_request`
(`llviewermessage.cpp`), `LLWorldMapMessage` tracking glue.

Builds on: world-map tracking + teleport-from-track.

Audit 2026-10-15: unblocked. The tracking state this reuses exists without
[[viewer-world-map-tracking-teleport]] finishing — the shared `MapTracking`
target, which the map's click sets and the in-world beacon
(`sl-viewer-world-scene/src/beacons.rs`) draws. A region-name destination can go
through the same path a `secondlife:///app/worldmap/...` SLURL takes:
`sl-viewer-places/src/slurl_dispatch.rs` resolves the region name (a named
map-block request) and opens the map there (`LocationAction::ShowOnMap`,
`OpenWorldMap`). `Event::ScriptTeleport` (`ScriptTeleportRequest`) still has no
consumer.

Done 2027-01-01 (`sl-viewer-map/src/world_map/script_destination.rs`):

- The place is tracked in the shared `MapTracking`, so the map, the minimap
  and the in-world beacon point to it, and the map opens unless the request's
  flags say otherwise. A region the map has not heard of is searched for by
  name in the map's search field and tracked when the grid answers.
- `ScriptsCanShowUI` (the reference's setting, on by default) has a checkbox
  in the preferences; off, the requests are ignored.
- `sl-proto` tells a request without an `Options` block from one whose flags
  are 0 (`ScriptTeleportRequest::asked`). It read the first as the second,
  which is every `llMapDestination` on OpenSim: "do not show the map".
- Three new probes (`comms/map-destination`, `comms/map-beacon`,
  `comms/map-rate`) measured both grids, and the fake grid sends what each
  sends: `book/src/gridspec/lsl.md`, "Places a script points at".

Differences from the reference: a place is forgotten when the user tracks
something else while its region is looked up, and a height below zero, which
OpenSim's larger range allows there, is brought to zero, as the map's Z field
holds none.
