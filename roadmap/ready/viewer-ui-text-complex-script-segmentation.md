---
id: viewer-ui-text-complex-script-segmentation
title: Word and line breaks by dictionary for Thai, Lao, Khmer, Burmese and CJK
topic: viewer
status: ready
origin: found while measuring the caret in our parley fork (2027-01-01)
refs: [viewer-ui-text-caret-grapheme-motion, viewer-ui-text-font-family-selection, viewer-parley-0-14-port]
---

Context: [context/viewer.md](../context/viewer.md).

Thai, Lao, Khmer and Burmese are written without spaces between words, so where
a word ends, and with it where a line may break, takes a dictionary. Chinese and
Japanese need one for words only; their lines may break between most characters
without it.

The viewer has none. Bevy keeps it behind the feature
`complex_script_segmentation` (which turns on parley's `complex-scripts`), and
no crate of ours enables it. Laying out Thai in a probe of our fork without the
feature logged

```text
ICU4X data error: No segmentation model for complex script: Thai
```

What depends on it, in chat, IMs, notecards, profiles and every text field:

- where a line of Thai, Lao, Khmer or Burmese wraps;
- double click to select a word, Ctrl + arrow keys, and deleting by word, in
  those and in Chinese and Japanese.

How each of these behaves today has **not** been looked at beyond that message:
parley's `Cargo.toml` says it falls back to breaks between characters.

Do:

- write down what happens now: wrap a long Thai line in a narrow field, and
  double click into Thai and Japanese text;
- enable the feature where the viewer's Bevy features are chosen, and compare;
- measure what it costs: the size of the release binary (the dictionaries are a
  few megabytes, and Bevy names this as the reason for the feature), and the
  time to lay out long Thai and Japanese text;
- keep the error out of the log, whichever way it goes;
- add unit tests in `sl-viewer-ui-core` for a Thai line wrapped between words,
  and for word selection in Thai and Japanese, which also fail when the feature
  gets lost.

The feature uses `new_dictionary` for both segmenters, so the smaller LSTM
models of ICU4X are not an option without a change to our fork. If the size
turns out to matter, that is the place to look.

Not part of this: fonts. We bundle none for these scripts, and the host's are
used ([[viewer-ui-text-font-family-selection]]).
