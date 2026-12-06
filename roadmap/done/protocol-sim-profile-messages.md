---
id: protocol-sim-profile-messages
title: SimSession — decode profile requests and send profile replies
topic: protocol
status: done
origin: gridspec survey (2026-10-03)
refs: [gridspec-survey]
---

Context: [context/protocol.md](../context/protocol.md).

## What

Avatar properties, interests, picks, classifieds and notes have no server-side
decode or senders. Add them.

## How

Implement the behaviour the discovery task measured and the book's
`gridspec` chapter records, per `ImitatedGrid` flavour (a row in
`sl-fake-grid/src/imitates.rs` for every divergence), and hold it to the
measurement with the discovery task's conformance cases run against
`FakeSl` and `FakeOpensim`. See `roadmap/context/gridspec.md`.

The measured behaviour is in `book/src/gridspec/profiles.md` (the
`profiles` census): every UDP request and reply both grids answer, which
replies OpenSim volunteers after an edit (the profile and interests after
`AvatarPropertiesUpdate`, the empty picks list after `PickDelete`) and
Second Life does not, and the generic requests' NUL-terminated strings.

## Done (2026-12-06)

`SimSession` now decodes each profile, pick and classified request into a typed
`ServerEvent` (`sl-proto/src/sim_profiles.rs`). That covers the eleven UDP
messages and the four generic requests (`avatarpicksrequest`,
`avatarnotesrequest`, `avatarclassifiedsrequest`, `pickinforequest`). A generic
request is decoded only when its method name is NUL-terminated, since neither
grid answers one without the terminator. Otherwise it stays a verbatim
`ClientMessage`, as does one whose parameters are not the ids the method names.

The senders are `send_avatar_properties_reply`, `send_avatar_interests_reply`,
`send_avatar_groups_reply`, `send_avatar_picks_reply`,
`send_avatar_notes_reply`, `send_avatar_classified_reply`,
`send_pick_info_reply`, `send_classified_info_reply` and
`send_classified_click_through`. The list replies are split across as many
messages as they need. The charter field goes out as its bytes, with no
terminator.

Each grid's quirks (the replies OpenSim volunteers, Second Life's groups and
click-throughs, the listing fee) are left to the driver, which is
[[server-fake-grid-profiles]], now unblocked. The symmetry test's raw-forward
ledger lost the profile family. A round trip in `tests/sim_session.rs` holds
every request and reply field for field, and unit tests cover the
generic-request decoder. The book's profiles chapter describes the simulator
side.
