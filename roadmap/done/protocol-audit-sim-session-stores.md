---
id: protocol-audit-sim-session-stores
title: SimSession's 54 fields mix the driver's serving stores with the circuit
topic: protocol
status: done
origin: static code audit (2026-08-26)
points: 8
refs: [protocol-audit-session-god-object, protocol-audit-extract-lludp-transport]
---

Context: [context/protocol.md](../context/protocol.md).

The server half of [[protocol-audit-session-god-object]], left for its own
round. `SimSession` (`sl-proto/src/sim_session.rs`) is ~54 fields, about 35 of
them **driver-populated serving stores** — what this simulator would answer
with (`region_materials`, `object_media`, `object_costs`, `environments`,
`parcels`, `experiences`, the two inventory trees, …) — sharing one struct with
the live circuit state (its [`ReliableLink`], the arrival/teleport bookkeeping,
the timers) and with the outbound queues.

The two halves have different lifetimes and different owners: a serving store
is written by the driver before or between sessions and read on request, while
the circuit state is the session's own and dies with it. They read as one flat
struct today, so nothing says which is which.

Shape the client side settled on (`WorldCache`, `Transfers`): extract a **type**
per group that owns the fields *and* the operations that have to touch all of
them at once, and leave the I/O — the events, the diagnostics, the sends — on
the session. Candidate groups, to be confirmed against the code:

- the serving stores the driver seeds (one type, or one per subsystem where a
  group has real operations of its own rather than being a map);
- the per-agent / per-circuit session state the simulator keeps for the client
  it is talking to.

Note the constraint that shapes this: a per-area module split of
`impl SimSession` is not available (see "Decomposing a god object here" in
[context/protocol.md](../context/protocol.md)), so the win has to come from the
types, not from moving methods between files.

`SESSION_FLOW_COVERAGE` and its pinned-table test must keep passing unchanged —
it is the parity contract, not an implementation detail.

Audit 2026-10-15: still open and grown — `SimSession` now has 67 fields
(the newer ones include `money_balance`, `script_grants`, `offline_messages`,
`attachment_resources`, `land_resource_*` and `voice`), and no serving-store
type has been extracted yet.

## Done (2026-12-04)

`SimSession` had **74** fields, not 67. It has 32 now: five groups left for
types of their own under `sl-proto/src/sim_session/`, each owning the
operations that touch its whole group, while the events, sends and
diagnostics stay on the session.

- **`ServingStores`** (`stores.rs`, 23 fields): everything the driver seeds
  and the capabilities answer from, including the two inventory trees,
  environments, media, costs, parcels, experiences, voice, display names,
  preferences, wearables, balance and bake. It owns the environment fallback
  (agent's own, then the parcel's, then the region's) and the PUT/DELETE
  merges, the `LSLSyntax` id the feature document advertises whichever is set
  first, the picker search, the preference merge, the cost lookups and sum,
  the parcel-rectangle lookup and the charge. `offline_messages` is the one
  store a close still clears, as before.
- **`GridBehaviour`** (`behaviour.rs`, 10 fields): the Second Life / OpenSim
  knobs (dialects, bare environment replies, parcel environments, withheld
  logout reply, timeout kick, zero-tail coding, update ownership,
  `AttachmentResources` label). The driver sets them, and the handlers only
  read them.
- **`SimTransfers`** (`transfers.rs`, 5 fields): the Xfer files, sends, pulls,
  id counter and parked asset transfers. It owns the id minting, the expiry
  sweeps, the next deadline and what a close releases. It is the server twin
  of the client session's `Transfers`.
- **`ParkedUploads`** (`uploads.rs`, 5 fields): the first halves of two-step
  uploads and the uploader's stuck state, which a close does not reset.
- **`PeriodicFeeds`** (`feeds.rs`, 4 fields): telemetry, wind and the coarse
  lists. It owns the cadence (what is due and re-arming it, arrival and
  child-demotion re-arms) and builds the coarse list.

`region_id` stays on the session beside `region_handle`: it is the region's
identity, not a store. What is left on `SimSession` is the circuit and the
agent it hosts — addresses and ids, the `ReliableLink`, ping, the event
queue, presence, arrival, sit, script questions and grants, chat sessions,
interest list, handshake flags, teleport cancel and the id serial. That is
the "per-agent / per-circuit state" candidate. It is the session's own, and
moving it into a further type would only rename the session.

`SESSION_FLOW_COVERAGE` and its pinned test are untouched. The 22 new unit
tests cover each type's operations.
