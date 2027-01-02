---
id: viewer-world-map-tracked-friend-stuck-at-selection
title: A friend tracked on the world map once stayed at the agent's own region
topic: viewer
status: bugs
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

All four variants passed when run on their own right after, and the next full
suite run passed too.

## What it says

`follow_tracked_friend` (`sl-viewer-map/src/track_friend.rs`) asks the grid
with `FindAgent` at the pick, and again every 29.7 s while it hears nothing. So
one lost answer does not explain a full minute.

It does not ask again while the viewer has a body for the friend
(`avatars.root_entity_of`), and `tracked_position` prefers that body's place to
the grid's word. A body of Beta's left over from the old region, or added by a
late update after the teleport emptied the world, would be read against the new
region's origin. That would give a place in `Far Region`, and stay that way.
This is a guess from the code; nothing has shown such a body yet.

## To find out

- Whether `AvatarState` can still hold, or gain, an avatar of the region left
  behind after a distant teleport.
- When it recurs, whether `FindAgent` went out a second time, and whether an
  answer came (`RUST_LOG=sl_proto::wire=trace`). No second request points to a
  leftover body.
