---
id: protocol-llsd-cross-codec-unwritable-values
title: An LLSD value read in one form can be one another form cannot write
topic: protocol
status: ready
origin: found while doing protocol-audit-decoder-fuzz-harness (2026-12-02)
points: 3
refs: [protocol-audit-decoder-fuzz-harness]
---

Context: [context/protocol.md](../context/protocol.md).

The decoder fuzz targets (`fuzz/`, see `book/src/tools/fuzzing.md`) hold each
LLSD codec to its **own** round trip: whatever `parse_llsd_binary` accepts,
`to_llsd_binary` must write so that it reads back, and likewise for notation
and XML. They do not cross codecs, and a value admitted by one form's reader
can be one that another form's writer cannot write readably. Two cases are
known from reading the code; neither has been fuzzed.

- **A non-finite real.** Binary LLSD carries any `f64`, so a `Real` can be NaN
  or infinite. Notation writes it with Rust's `Display`, giving `rNaN` or
  `rinf`, which `parse_llsd_notation` refuses (and the reference, whose
  `istr >> real` fails on it, refuses too). XML writes `<real>NaN</real>`,
  which our XML reader accepts only because Rust's `f64::from_str` accepts
  `NaN` and `inf`. What the reference's XML reader makes of it has not been
  checked. The XML writer's own comment says "LLSD trees from the wire never
  carry NaN/infinity", and that is not true of a binary body.
- **A control character in a string or key.** Binary and notation carry any
  UTF-8. `push_escaped` writes U+0001–U+001F (other than tab, newline and
  carriage return) raw, which is not legal XML 1.0, so roxmltree refuses the
  document. The reference's `escapeString` writes `?` in their place: the
  document stays legal, and the character is lost.

Both matter wherever the viewer re-serialises something it received in
another form. The settings and material assets read as notation or binary and
written as XML are the obvious places to check first.

Scope:

1. Add a cross-codec fuzz target, read as binary and written as notation and
   as XML, then read back, and let it confirm the two cases above and find any
   others.
2. Decide each case against the reference. A writer that cannot represent a
   value either refuses it or writes the reference's substitute. Writing
   something its own reader refuses is the one choice that is never right.
