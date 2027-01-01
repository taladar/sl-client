---
id: viewer-ui-text-caret-grapheme-motion
title: The caret steps over whole graphemes (our parley fork)
topic: viewer
status: done
origin: found by hand-testing the F4 demo after the grapheme-delete fix (2026-07)
refs: [viewer-ui-text-grapheme-backdelete, viewer-ui-text-parley-pr-backdelete, viewer-ui-text-foundation, viewer-parley-0-14-port]
---

Context: [context/viewer.md](../context/viewer.md).

The arrow keys, a click and a byte index could all put the caret **inside** a
grapheme: a layout cluster in parley 0.11 is one `char`, and `Cursor` stepped by
cluster. Arrow keys took 7 steps over `👨‍👩‍👧‍👦`, 3 over `각` in jamo, and 2
over a flag, `❤️`, `e` + acute or a CRLF, and a click landed on any of those
steps.

Filed upstream as <https://github.com/linebender/parley/issues/694> in July 2026
and held for a design decision. On 2027-01-01 the user decided that the text
stack is fixed in our own fork without upstreaming. Parley 0.12 has meanwhile
made a cluster a whole grapheme, which comes to us with Bevy 0.21
([[viewer-parley-0-14-port]]).

## Outcome (2027-01-01)

Fixed in `taladar/parley`, branch `sl-client-upgrade-2027-01`:

- the analysis marks every character that continues a grapheme, over the whole
  text, so that a style change inside one does not split it; the mark is a flag
  of the cluster;
- `Cursor` takes the grapheme for its unit in `next_visual`, `previous_visual`,
  `from_point` and `from_byte_index`, and with them selection, word motion and
  the vertical moves; motion stays visual, so bidi text works as before;
- a click goes to the nearer edge of the whole grapheme, not of the character
  under it.

**Bug fixed on the way:** in right-to-left ligatures (and every letter with
marks in Hebrew or Arabic) each character had the analysis of its neighbour, so
the word boundaries there were one character off.

Not changed: accessibility still counts characters (`bevy_text` does not use
that part of parley), and the arrow keys move in visual order.

Tests: `parley/src/tests/test_graphemes.rs` in the fork, and
`the_caret_never_stands_inside_a_grapheme` in `sl-viewer-ui-core`.
