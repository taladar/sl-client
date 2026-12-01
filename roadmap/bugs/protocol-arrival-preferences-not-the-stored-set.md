---
id: protocol-arrival-preferences-not-the-stored-set
title: Second Life's arrival AgentStateUpdate is taken for the stored preferences, and is not
topic: protocol
status: bugs
origin: viewer-agent-hover-height-ingest, aditi probes (2026-12-01)
refs: [protocol-agent-preferences-read-unanswered-on-sl, viewer-agent-hover-height-ingest, viewer-hover-height, protocol-cap-update-agent-information]
---

Context: [context/protocol.md](../context/protocol.md).

## Observation

The session surfaces the `preferences` of every `AgentStateUpdate` as
`Event::AgentPreferences` and answers reads from the last set stated
(`Session::stated_agent_preferences`). On aditi the push does not hold the
stored values. One account on 2026-12-01:

| Source | `access_prefs.max` | `hover_height` |
| --- | --- | --- |
| login response | Adult (`preferred_maturity`) | - |
| `AgentStateUpdate` at each of five logins | `PG` | 0 |
| reply to any `AgentPreferences` POST | `A` | as set |
| `AgentStateUpdate` after a teleport, hover set to 0.3 | `PG` | 0 |
| POST reply in that region | `A` | 0.3 |
| `AgentStateUpdate` after the teleport back | `A` | 0 |

Our own `AppearanceHover` block agreed with the POST replies throughout. The
other fields had their default values in both, so they show nothing.

## Likely effect, not yet reproduced in the viewer

`ingest_maturity_events` (`sl-viewer-preferences/src/preferences_general.rs`)
adopts the push as the grid's value, so the maturity preference would show
General for an Adult account and be saved as that. A conformance case that
reads the preference to restore it later (`teleport-access-refused`,
`teleport-lure-rated`) could restore `PG` in place of the real value.

## To find out

- Whether the push states defaults, or values from before the simulator has
  loaded the account's. The second arrival in the same region said `A`, which
  fits the second.
- Whether the viewer does show and save General, with a fresh settings
  directory.

Then give the pushed set and a reply to a change different standing, so that a
push does not replace a known value. Correct the documents that call the push
the stored set: `book/src/content/region.md` § Agent preferences,
`book/src/gridspec/region-arrival.md`, and the comments on
`answer_agent_preferences_request` and `Event::AgentPreferences`. The fake
grid's Second Life flavour pushes the stored set too.
