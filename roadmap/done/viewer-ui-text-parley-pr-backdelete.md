---
id: viewer-ui-text-parley-pr-backdelete
title: Backspace takes marks one by one where they are typed so (our parley fork)
topic: viewer
status: done
origin: split out of viewer-ui-text-grapheme-backdelete (2026-07)
refs: [viewer-ui-text-grapheme-backdelete, viewer-ui-text-caret-grapheme-motion, viewer-parley-0-14-port]
---

Context: [context/viewer.md](../context/viewer.md).

Started as the upstream submission of [[viewer-ui-text-grapheme-backdelete]]
(<https://github.com/linebender/parley/pull/693>), whose review rightly said
that backspace should be finer than a grapheme: most toolkits delete one code
point at a time outside emoji. On 2027-01-01 the user decided against
upstreaming, so the rule is ours to choose, and chose the one below.

## The rule

| grapheme | backspace takes |
| --- | --- |
| emoji sequence, flag, keycap, CRLF | all of it |
| Latin, Greek, Cyrillic, kana, Hangul, with marks | all of it |
| any other script (Arabic, Hebrew, Thai, Indic, …) | the last code point |
| a character with a variation selector | both |

In the scripts of the third row the marks are typed one by one, and a wrong one
should not cost the letter. Forward delete takes a whole grapheme everywhere, as
Android, Chrome and GTK do.

The measurements against the rules of five toolkits are on the fork's branch
`research/traversal-fact-finding`.

## Outcome (2027-01-01)

`backdelete` in `taladar/parley`, branch `sl-client-upgrade-2027-01`. Tests:
`test_graphemes.rs` in the fork, and
`backspace_deletes_graphemes_or_marks_by_script` in `sl-viewer-ui-core`.
