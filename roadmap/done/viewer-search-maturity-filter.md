---
id: viewer-search-maturity-filter
title: Search asks for every rating whatever the account is allowed to see
topic: viewer
status: done
origin: noticed auditing maturity enforcement while doing test-fake-grid-imitates-economy (2026-09-08)
points: 2
refs: [protocol-account-benefits-package, viewer-region-entry-maturity-gate]
---

Context: [context/viewer.md](../context/viewer.md).

`DirFindQuery` carries three include-flags — `DFQ_INC_PG`, `DFQ_INC_MATURE`,
`DFQ_INC_ADULT` — and `sl-proto` types all three
(`DirFindFlags::{INC_PG, INC_MATURE, INC_ADULT}` in `types/directory.rs`).

**Audit 2026-10-15: half of the original finding was wrong or is outdated.**
`sl-viewer-search/src/search.rs` does set the rating bits: `maturity_flags`
reads the reference's per-category checkboxes (`SearchPlacesPG` / `…Mature` /
`…Adult` and their Groups, Land, Events and Classifieds twins; General and
Moderate on, Adult off by default) and `dispatch_query` unions them into every
`DirFindQuery`, `DirPlacesQuery`, `DirLandQuery` and `DirClassifiedQuery` it
sends, recomposed per
query. People carries none, as in the reference.

What remains is the **account** half. Nothing clamps those checkboxes by what
the account may see and has asked for: an account whose `PreferredMaturity`
is `PG` (or whose ceiling is below Adult) can still tick Moderate and Adult
and is sent those results. The reference disables the checkboxes the account
may not use and composes the flags from the preference too, recomputed when
the preference changes mid-session — and the General panel's maturity
conversation already raises that change.

Wanted:

- The checkboxes above the preference / entitlement disabled, and their bits
  left out of every query, following a mid-session preference change.
- A test. This is offline-testable end to end: the fake grid answers
  `DirFindQuery` and now has a maturity ceiling per account
  (`AccountConfig::maturity_ceiling` in `sl-fake-grid/src/accounts.rs`), so a
  case can set a preference, search, and assert the flags on the query the
  grid received — better than asserting the results, which would only prove
  the fixture.

The world map is the weaker sibling of the same gap and belongs here rather
than in an item of its own: `world_map.rs` renders a rating badge per region
(`worldmap-maturity-general` / `-moderate` / `-adult`) but never dims or hides a
region the account may not enter. Fix the badge's silence at the same time or
write down why not.

Acceptance: a search issued while the preference is `PG` sends a query whose
rating flags say `PG` only whatever the checkboxes say, the flags follow a
mid-session preference change, and a test pins the flags as the grid received
them.

## Done (2026-12-01)

`highest_shown_maturity` (`sl-viewer-world-api/src/content_rating.rs`) states
the rule once: the `PreferredMaturity` setting, held to the login's
`agent_access_max`. The general tab's maturity conversation writes the ceiling
to the shared `MaturityCeiling`. It is read for each query, so a change of the
preference counts from the next search.

- **Search**: ratings above it are left out of every query, and their boxes
  are disabled but keep their ticks. General only also sets
  `DFQ_PG_SIMS_ONLY`, as the reference does. The Web tab's `maturity`, which
  was always `gma`, follows the same rule.
- **No rating left** (General unticked while the preference is General, say):
  the search is refused and its status line says so. Sending no `DFQ_INC_*`
  bit would not narrow it, since those bits also mark a viewer that knows of
  them. The reference refuses when no box is ticked, with a
  `NoContentToSearch` tip.
- **World map**: Moderate and Adult event layers, and Adult land for sale, are
  neither requested nor drawn above it, as the reference draws them. The event
  toggles are disabled in the panel and the menu. A region's tooltip says when
  its rating is above the preference. Regions are not dimmed or hidden: the
  reference does neither, and a resident may raise the preference to go there.
- **Not changed**: the group picker still asks for every rating. Its module
  docs say why: it looks up a group somebody already named.

Tests: unit tests for the rule, the flags, the refusal, the boxes and the map
layers, and the end-to-end test
`a_search_asks_for_no_rating_above_the_preference`, which reads the flags of
the places query as the grid received it across changes of the preference.
