---
id: server-fake-grid-estate-actions
title: Fake grid — kick, eject, freeze, teleport home, estate messages and restarts
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey, gridspec-experiences, gridspec-estate]
---

Context: [context/server.md](../context/server.md).

## What

None of the estate actions is answered. Remove agents, teleport them home,
deliver estate messages and restart notices per flavour.

Estate rights are not modelled at all yet, so the fake grid also applies a
`RegionExperiences` POST from anyone; Second Life answers a non-manager's
`405 Method Not Allowed` ([[gridspec-experiences]],
`book/src/gridspec/experiences.md`).

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## Measured by gridspec-estate (2026-10-17)

`book/src/gridspec/estate.md` has OpenSim's answer to every action, as the
estate owner on a resident in the region; Second Life's only as a resident
without rights. Already in the fake grid: the region and estate messages, the
first restart notice (each flavour's form), the `EstateAccess` capability and
both lists after an allowed/banned change. Still to do, per flavour:

- freeze / unfreeze / a freeze wearing off after 30 s, and eject (with a ban)
  — the alerts to both avatars, B moved; Second Life's keyed refusals
  `AvatarFreezeFailure` / `AvatarEjectFailed` for a resident;
- `teleporthomeuser` / `teleporthomeallusers` (OpenSim sends the sender home
  too) and a ban sending its subject home, kicking one with no home;
- `kickestate` (`KickUser` "You have been kicked out", then the close);
- the restart countdown's later notices (OpenSim: every 2 min, then 30 s,
  then 15 s) and the restart itself ("The simulator is going down.");
- then add `Grid::FakeSl` / `Grid::FakeOpensim` to the `estate` census's
  grids and hold the fake flavours to it.

## From server-lsl-lib-ossl-land-writers (2026-11-15)

`osRegionRestart` (and its message overload) now sends its first notice as
OpenSim's `RestartModule` does — an `AlertMessage` to every avatar, the
script's text or OpenSim's own with the time spelled out — and calls a
restart off under 15 seconds with the agent alert `Region restart has been
aborted`. The alerts still due (seconds before the restart, OpenSim's 2 min /
1 min / 30 s / 15 s steps) are kept in `region_edits::RegionEdits::restart`;
the countdown here should send them and restart the region, for a script's
restart as for an estate one (which does not record itself there yet).

## Done (2026-12-07)

A new `sl-fake-grid` module, `estate_actions`, answers what an estate manager
or a land's owner does to another avatar, one responder a session, after the
asking session let its lock go: freeze and unfreeze (the avatar held still by
`movement::advance`, the freeze wearing off after 30 s unless let go or
frozen again), eject (to the nearest point of another parcel or the region's
nearest edge, with a ban onto the parcel's ban list), `teleporthomeuser`,
`teleporthomeallusers` (sender too, twice each, after a `VIA_LOCATION` start),
`kickestate`, and a ban sending its subject home; an avatar with no home is
kicked with OpenSim's words. Rights are OpenSim's (`GP_LAND_ADMIN`, estate
managers; gods and managers beyond an eject), the asker's checked first so
`FakeSl` answers a resident's refusal with Second Life's keyed alert
(`EstatePolicy::land_admin_refusals`). A manager added through
`estateaccessdelta` holds the powers from its next request on, and a session
logging in reads the estate's list. A restart is counted down
(`region_edits::Countdown`, ticked by `scripts::region_life`) for an estate's
restart and a script's alike, its notices sent at OpenSim's schedule and every
resident kicked "The simulator is going down." at the end; `-1` cancels on
`FakeSl` and puts it off an hour, three times, on `FakeOpensim`
(`EstatePolicy::restart_recall`). `osRegionRestart`'s `RegionEdit::Restart`
carries every notice's text. A resident's `RegionExperiences` POST is refused
`405 Method Not Allowed` (`SimSession::set_region_experiences_writable`). The
stock estate states OpenSim's flags (`STOCK_ESTATE_FLAGS`) and a ban's date.
The `estate` census runs on both fake flavours and joins the offline list;
`home_all` is held to one round and its count recorded apart. B's set-home at
the centre is exempt on `FakeOpensim`: the live region's telehub allows it —
`server-fake-grid-telehubs`.
