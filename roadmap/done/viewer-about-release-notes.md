---
id: viewer-about-release-notes
title: Link the simulator's release notes from the About floater
topic: viewer
status: done
origin: protocol-reference-capabilities triage (2026-10-04)
refs: [protocol-reference-capabilities]
---

Context: [context/viewer.md](../context/viewer.md).

Both grids grant `ServerReleaseNotes`. Firestorm GETs it with redirects off and
reads the `Location:` header as the release-notes URL, shown in the About
floater. Our About floater shows the simulator version only. Fetch the URL and
add the link.

Every capability adopted here goes into `REQUESTED_CAPABILITIES`
(`sl-proto/src/session.rs`), is used where the region grants it, keeps the
existing path where it does not, and is served by the fake grid per flavour as
`seed-capabilities` measured it (`book/src/gridspec/capabilities.md`). Shapes
and Firestorm references: `book/src/comms/caps-reference.md`.

## Done (2026-12-23)

- **Measured** by the new conformance case `server-release-notes` on aditi,
  the local OpenSim and both fake flavours
  ([Capabilities § The simulator's release notes](../../book/src/gridspec/capabilities.md#the-simulators-release-notes)):
  Second Life answers `301`, no media type, empty body, to
  `https://releasenotes.secondlife.com/simulator/<release>.html`, the release
  being the last word of the simulator's version; OpenSim answers `302` as
  `text/html;charset=UTF-8` to its configured page,
  `http://opensimulator.org/wiki/0.9.2.1_Release` by default.
- **Client**: `CAP_SERVER_RELEASE_NOTES` is requested;
  `Command::RequestServerReleaseNotes` sends the GET with redirects off in
  both runtimes (transient statuses retried with the shared backoff), which
  hand the session the status and `Location:` through
  `sl_proto::server_release_notes_answer`, or the reason through
  `server_release_notes_failure`; the session surfaces
  `Event::ServerReleaseNotes` (`Page`, `NoPage { status }`,
  `Unanswered { reason }`). A REPL `request_server_release_notes` sends it.
- **Fake grid**: `SimCaps` serves the name with `ReleaseNotesStyle`, each
  flavour its grid's status, media type and page
  (`ImitatedGrid::release_notes_style`).
- **Viewer**: the About floater asks once per region while it is open (again
  after a region change; "(the region offers none)" where the map lacks the
  capability), adds a "Simulator release notes" line to the support block
  ("Retrieving..." until answered, the error otherwise), and a Release Notes
  button, refused until a page starting with `http` is known, which opens it
  as a chat link is opened: a trusted Second Life host in the embedded
  browser, any other in the system browser.
- Tests: the answer codec, the session's surfacing, both fake redirects, the
  floater's lines, links and once-per-region asking, and the About e2e stages
  on both flavours now check the line and the enabled button.

Differences from the reference: it asks each time the floater opens, we once
per region while it is open; it turns SSL verification off for this GET, we
do not; an answer still in flight when the region changes can be taken for the
new region's if it lands after the new question was sent.
