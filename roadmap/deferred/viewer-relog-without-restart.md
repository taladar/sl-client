---
id: viewer-relog-without-restart
title: Log in again in the same process (session-scoped stores reset)
topic: viewer
status: deferred
origin: review of viewer-disconnect-screen (2026-12-25)
refs: [viewer-disconnect-screen]
---

Context: [context/viewer.md](../context/viewer.md).

The disconnect screen's **Log In Again** ([[viewer-disconnect-screen]]) ends
the run and has the binary start itself again (`disconnect_screen::start_again`,
`LoginOutcome::log_in_again`). That works, but it closes and reopens the window,
cannot be covered by an e2e stage (the new process is outside what a stage
tracks), and may race the old process for the embedded browser's cache.

Most of what a relog in the same App needs already exists:

- `sl-viewer-world-api`'s `WorldScoped` stores purge themselves on a distant
  teleport, and the old region's entities are despawned with them;
- `sl-client-bevy` clears its region and parcel entities on logout and
  disconnect (`clear_world`), and its plugin takes a new `SlLogin` once a
  session has ended.

What is missing is the state that outlives a teleport but belongs to one
login: the inventory model, friends, groups, IM sessions and conversations,
the agent identity, the account-scope settings identity, per-avatar caches and
the like. `world_scoped` deliberately keeps these, and nothing declares them as
per-login.

## Scope

- A `SessionScoped` marker and `init_session_scoped`, mirroring `WorldScoped`:
  each store declares its own scope where it is registered, and a session reset
  runs the world purge plus every session purge.
- An audit of the viewer's resources (around 1,200 `init_resource`
  registrations across the viewer crates) into world-scoped, session-scoped,
  and kept for the process (asset caches keyed by grid-wide UUIDs, the user's
  own settings, the UI). A test in the style of the render matrix's
  "nothing left behind" check should hold a reset App to a fresh one.
- Log In Again then resets and sends a fresh `SlLogin` (credentials mode) or
  goes back to the login screen, and `start_again` goes. The same reset gives
  Avatar ▸ Log Out to the login screen.
- An e2e stage covering it: kicked, Log In Again, arrived again with no
  trace of the first session.

Deferred because the audit is its own body of work, and a store wrongly kept
silently carries the last session's data into the next, the failure
`world_scoped` was written to prevent.
