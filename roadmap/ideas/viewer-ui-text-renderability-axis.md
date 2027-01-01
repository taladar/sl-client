---
id: viewer-ui-text-renderability-axis
title: Skip emoji fonts that swash cannot paint (our parley fork)
topic: viewer
status: ideas
origin: found while working viewer-ui-text-font-family-selection (2026-07)
refs: [viewer-ui-text-font-family-selection, viewer-ui-text-emoji-presentation, viewer-parley-0-14-port]
---

Context: [context/viewer.md](../context/viewer.md).

parley picks a font by family, attributes and whether its `cmap` has the
characters. Whether `swash` can paint the font's glyphs is not asked, so an
emoji font with only `COLRv1` glyphs (the one most Linux hosts have) is taken
for a match and then paints **nothing**, not even tofu.

We avoid the usual case by bundling a `CBDT` emoji font and binding the `Emoji`
generic to it ([[viewer-ui-text-font-family-selection]]). What is left is a
safety net, for instance for an emoji newer than our bundled font that falls
back to the host's.

Do, in our fork: in `select_font`, pass over a face for an emoji cluster when
its only colour glyphs are in a format `swash` lacks (`COLRv1`, `SVG`). As the
fork has one consumer, the formats can be fixed there; no API is needed.

Not planned: `COLRv1` in `swash` (<https://github.com/dfrg/swash/issues/21>, a
big specification). Filed upstream in July 2026 as
<https://github.com/linebender/parley/issues/695>; we no longer wait for it.
