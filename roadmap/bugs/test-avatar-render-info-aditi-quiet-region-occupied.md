---
id: test-avatar-render-info-aditi-quiet-region-occupied
title: avatar-render-info's quiet region on aditi has a resident in it
topic: test
status: bugs
origin: test-conformance-live-drift-2026-12 (2026-12-04)
refs: [test-conformance-live-drift-2026-12]
---

Context: [context/test.md](../context/test.md).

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
