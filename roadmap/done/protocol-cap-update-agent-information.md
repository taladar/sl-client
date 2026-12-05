---
id: protocol-cap-update-agent-information
title: Set the maturity preference over UpdateAgentInformation
topic: protocol
status: done
origin: protocol-reference-capabilities triage (2026-10-04)
refs: [protocol-reference-capabilities, viewer-region-entry-maturity-gate]
---

Context: [context/protocol.md](../context/protocol.md).

Both grids grant `UpdateAgentInformation`. Firestorm sets the maturity
preference by POSTing `{access_prefs:{max:"PG"|"M"|"A"}}` and checks the echoed
`{access_prefs:{max}}`. Our viewer sends `access_prefs.max` through
`AgentPreferences` instead, which Firestorm never uses for maturity — and
nothing has checked that Second Life honours it there (OpenSim serves both from
one handler).

Measure first (a conformance case setting the preference both ways on aditi and
reading it back), then send it the way Firestorm does where granted.

Every capability adopted here goes into `REQUESTED_CAPABILITIES`
(`sl-proto/src/session.rs`), is used where the region grants it, keeps the
existing path where it does not, and is served by the fake grid per flavour as
`seed-capabilities` measured it (`book/src/gridspec/capabilities.md`). Shapes
and Firestorm references: `book/src/comms/caps-reference.md`.

## Outcome (2026-12-05)

Measured by the new conformance case `maturity-preference` on aditi, OpenSim
and both fake flavours (`book/src/gridspec/capabilities.md` § The maturity
preference). Both grids serve `UpdateAgentInformation` with their
`AgentPreferences` handler. A write over either capability is stored, answered
with the full stored set, and read back over the other. A POST that sets
nothing is refused `400` on Second Life and echoed on OpenSim, the same as
`AgentPreferences`. So Second Life does honour `access_prefs.max` over
`AgentPreferences` as well (the `teleport-access-refused` records had already
shown that).

Adopted: `CAP_UPDATE_AGENT_INFORMATION` is requested, and the new
`Command::SetMaturityPreference(Maturity)` POSTs `{access_prefs:{max}}` to it
where granted and to `AgentPreferences` otherwise, in both runtimes, through the
shared `sl_proto::maturity_preference_post`. The reply is decoded as an
`AgentPreferences` reply. A full set is kept as the stored set. A reply naming
only the preference (OpenSim's `BunchOfCaps` stub, which a stock region does not
answer with) changes only that field. The viewer's maturity control and a REPL
command `set_maturity_preference` use it. `SimCaps` serves the name with its
`AgentPreferences` handler. `EmptyPreferencesPost` became `PreferencesStyle`,
which now also carries each grid's media types (OpenSim's
`text/html;charset=UTF-8` everywhere, Second Life's `text/plain` refusal).
