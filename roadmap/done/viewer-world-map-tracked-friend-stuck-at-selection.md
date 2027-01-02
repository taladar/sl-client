---
id: viewer-world-map-tracked-friend-stuck-at-selection
title: A friend tracked on the world map once stayed at the agent's own region
topic: viewer
status: done
origin: the commit hook's suite run for viewer-chat-timestamps (2027-01-02)
refs: [viewer-chat-timestamps]
---

Context: [context/viewer.md](../context/viewer.md).

## Observation

The end-to-end test
`map_tracking::test::a_friend_and_a_landmark_are_tracked_from_the_map`
(`second_life::in_process`) failed once in the commit hook's full suite. Alpha
teleports from `Fake Region` to `Far Region`, ten regions east, opens the world
map and picks Beta, who stayed behind, from My Friends Online. The map's
location line then read `Far Region (128, 128, 0)` for the whole 60 s wait,
where it should have named `Fake Region`.

## Cause

The fake grid, not the viewer. On `TrackAgent` its Second Life flavour took the
friend's position without the region it is in, and added the friend to the
coarse locations of the region the *tracker* is in. Beta, at (128, 128) in `Fake
Region`, was announced at (128, 128) in `Far Region`. The viewer drew a dot for
Beta there, took that for an avatar in view, as it should, and so neither used
the `FindAgent` answer nor asked again.

The answer to `FindAgent` comes first, so for a moment the map was right. The
test passed when it looked within that moment, and failed on a loaded machine
when the next coarse update was quicker. The position was also the one at the
time of the `TrackAgent`, so a friend that left the region while tracked stayed
on the coarse feed.

The first guess, a body of Beta's left over from the old region, was wrong.

## Done (2027-01-02)

- `SimSession::set_coarse_prey` takes only whom the agent tracks. The coarse
  feed points `Prey` at that avatar while the region lists it, and never adds
  it.
- `a_tracked_friend_in_another_region_is_not_listed_coarsely`
  (`sl-fake-grid`): a friend is pointed at while in the region, and neither
  listed nor pointed at after it leaves, nor when tracked from afar.
- The map test waits for two more coarse updates after the pick and checks the
  location again. With the old behaviour put back it failed in both backends of
  the Second Life flavour, with the text above.

What Second Life sends for a tracked friend in another region was not measured
(`book/src/gridspec/friends.md`).
