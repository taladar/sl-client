---
id: test-avatar-render-info-aditi-quiet-region-occupied
title: avatar-render-info's quiet region on aditi has a resident in it
topic: test
status: deferred
origin: test-conformance-live-drift-2026-12 (2026-12-04)
refs: [test-conformance-live-drift-2026-12]
---

Context: [context/test.md](../context/test.md).

**Do not pick this task up again.** Nothing in the code is left to do: we
cannot make an empty region on aditi, and every region within reach of Ahern
is occupied or refuses teleports (see *The search* below). The case already
looks for an empty one on every run. Move this task back only when aditi's
regions change, for example when Ahern is found empty or a usually empty region
turns up elsewhere on aditi.

`avatar-render-info` takes both avatars to Ahern (`QUIET_REGION`), since every
render-info read counts each viewer and entry in the region. Since
[[test-conformance-live-drift-2026-12]] the case waits for a
`CoarseLocationUpdate` there. If it lists anybody besides A and B, the case
stops with a harness state error, where before it recorded "1 other(s)" into
every read.

Two runs eight hours apart, 2026-12-03 23:11 and 2026-12-04 07:23 UTC, both
found one other avatar in Ahern. It looks like somebody who stays there.

Possible ways forward:

- choose the region from a list of candidates, taking the first that is
  empty;
- read the map's agent-location items (`MapItemRequest`, agent locations) to
  find an empty region, instead of naming one;
- run the case again later and see whether Ahern has emptied.

## The search (2026-12-04)

`move_to_quiet_region` no longer names one region. It takes Ahern and then
every region the world map shows in nine 7×7 windows around it (aditi leaves a
21×21 window unanswered, and a window with no region in it gets no answer at
all, so each first block is awaited only 5 s). A candidate whose agent
locations (`MapItemRequest` type 6, the sum of `Extra`) show anybody is passed
over without a visit. A goes to the first of the rest and stays if the region
takes the teleport and its coarse locations show nobody else; B follows, and
the coarse locations are read once more. When nothing fits, the state error
lists each candidate and why it was passed over.

Five aditi runs on 2026-12-04, 09:08 to 10:19 UTC, all ended in that error.
The map around Ahern holds five regions, and none was usable:

| region | cell | what it was |
| --- | --- | --- |
| Ahern | 997,1002 | the map shows 1 every time |
| Morris | 997,1001 | the map shows 2 to 4 (a sandbox) |
| Dore | 996,1002 | refuses the teleport, `invalid_tport` |
| Bonifacio | 996,1001 | refuses the teleport, `invalid_tport` |
| Mauve | 999,1007 | the map shows 10 (the build sandbox; rated Adult, which the avatars may enter) |

The fixtures' `ban_line_regions` were tried as candidates too and dropped: the
map knows none of the old-mainland names in that list (`Plum` and the rest) on
aditi.

Open: the case cannot pass on aditi until Ahern empties, or a region elsewhere
on aditi turns up that is usually empty. A candidate list would then need
names, perhaps from the fixtures file.
