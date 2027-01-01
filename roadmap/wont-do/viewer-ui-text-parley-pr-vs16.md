---
id: viewer-ui-text-parley-pr-vs16
title: Upstream PR — parley: honour the emoji presentation selector (VS16)
topic: viewer
status: wont-do
origin: split out of viewer-ui-text-emoji-presentation (2026-07)
refs: [viewer-ui-text-emoji-presentation, viewer-ui-text-font-family-selection, viewer-parley-0-14-port]
---

Context: [context/viewer.md](../context/viewer.md).

This was only the submission of a fix we have had in our parley fork since July
2026 ([[viewer-ui-text-emoji-presentation]]), as
<https://github.com/linebender/parley/pull/692>. On 2027-01-01 the user decided
that the text stack is fixed in our own fork without upstreaming.

Two findings to keep:

- the fix prefers the emoji font even over a requested family that has colour
  glyphs of its own. That does not touch us: our text fonts have none
  (`bundled_sans_has_no_colour_tables`);
- parley 0.14 still draws `❤️` in the text font (measured), so the fix has to
  come along in [[viewer-parley-0-14-port]].
