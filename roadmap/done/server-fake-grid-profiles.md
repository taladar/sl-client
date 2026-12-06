---
id: server-fake-grid-profiles
title: Fake grid — profiles, picks, classifieds and notes with each grid's quirks
topic: server
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
blocked_by: [gridspec-profiles, protocol-sim-profile-messages]
---

Context: [context/server.md](../context/server.md).

## What

Store and serve profiles; OpenSim's ignored queries and volunteered replies as
flavour rows.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

## From the census (2026-10-15)

Hold the store to `book/src/gridspec/profiles.md` and make the `profiles`
census run on both fake flavours (add them to its `grids`). Second Life's
flavour also serves `AgentProfile` (GET of the whole profile with its
`undef` texts, string `partner_id`, no `online` for a stranger and no
`hide_age`; PUT of any keys, `200` with no body) and sets an uploaded
profile image in its field (`ServerEvent::ProfileImageUploaded` already
stores the image). Flavour rows: the volunteered replies above; a L$0
classified refused on Second Life with "Invalid price for listing,
classified not published." and L$50 charged; OpenSim's classified delete
failing with "/Error deleting classified"; a pick's `User` (the parcel's
owner on Second Life, its name on OpenSim) and position.

## From server-fake-grid-agent-avatars-shared (2026-11-07)

`e2e_two_avatars`' `a_live_profile_shows_its_avatar_online_with_its_groups`
runs on the fake grid but for this: take its `Need::LiveGrid` off once a
profile is served.

## From server-lsl-lib-ossl-avatars (2026-11-14)

OpenSim's NPCs answer a profile request with what a script set
(`osNpcSetProfileAbout`, `osNpcSetProfileImage`: the NPC module's
`INPC.profileAbout` / `profileImage`, read by `NPCAvatar`'s
`AvatarPropertiesRequest` handler). The fake grid's `scripts::npcs` refuses
both today with a "does not model profiles" log line; once a profile is
served, keep each on the NPC's record and answer an NPC's profile from it.

## Done (2026-12-06)

- **sl-proto** serves `AgentProfile` (`sim_agent_profile`): a GET of
  `{cap}/{avatar}` reaches the driver as `CapsDispatch::AgentProfileRead`, a PUT
  as `CapsDispatch::AgentProfileWrite` with the keys it carries
  (`AgentProfileWrite`); the driver answers with `agent_profile_response`
  (Second Life's shape from an `AgentProfileAnswer`),
  `agent_profile_unknown_response` (`404`) or `agent_profile_written_response`
  (`200`, LLSD `undef`). `DisplayNameStyle::styled` is public, so the answer's
  names are the people service's.
- **sl-fake-grid** keeps profiles, interests, notes, picks and classifieds for
  the whole grid (`profiles`, a `ProfileStore` on the core) and answers them
  per flavour through `ProfilesPolicy` (`ImitatedGrid::profiles_policy`): the
  caption byte, the publish flag, the groups and the 500-byte cut of a UDP
  profile; OpenSim's echo of an edit; a pick's `User` and place; OpenSim's
  emptied list after a pick's delete; Second Life's L$50 minimum, refusal and
  fee in two balance updates; each grid's classified record (OpenSim's PG
  rating of an unrated classified and its week-or-year expiry, from its own
  code); Second Life's record and click counts told unasked; OpenSim's failing
  delete. A profile image uploaded is set in the profile. `AccountConfig`
  takes a `ProfileSeed` (the member date, texts written before, notes, earlier
  classifieds).
- **NPCs**: `osNpcSetProfileAbout` and `osNpcSetProfileImage` (a texture in the
  prim by name, else a key) are kept, and an NPC's profile is answered as
  OpenSim's profile module answers it; notes about one are refused with its
  alert. The scripts test `an_npc_appears_…` reads one back.
- **The census** `profiles` runs on both fake flavours and is in the offline
  list. A pick's `User` is now stated as "the parcel's name" where it is the
  name of the parcel A stands on, and an answer's legacy names by whose they
  are. The harness seeds the primary as the live test avatars stand.
- **Corrected**: Second Life's pick `User` is not the parcel's owner. On aditi
  (2026-12-06) A stood on a group's sandbox in Bonifacio and the pick still
  read "Governor Linden"; the book's table said "the parcel's owner" from a
  run on the Governor's own land. The region's owner cannot be told apart from
  a fixed name there, since aditi sends a nil `SimOwner` and every measured
  region is mainland, so the fake grid's Second Life flavour sends the name
  as measured.
- `e2e_two_avatars`' `a_live_profile_shows_its_avatar_online_with_its_groups`
  runs on the fake grid (no `Need::LiveGrid`).

Left: a god's delete of a pick or classified, noted on
[[server-fake-grid-god-tools]].
