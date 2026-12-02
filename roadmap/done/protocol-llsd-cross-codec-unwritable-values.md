---
id: protocol-llsd-cross-codec-unwritable-values
title: An LLSD value read in one form can be one another form cannot write
topic: protocol
status: done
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

## Done (2026-12-02)

A new fuzz target, `llsd_cross` (`Target::LlsdCross` in `fuzz/src/checks.rs`),
reads binary LLSD and writes it back as notation and as XML. Each form must
read its output back as the same value, except for the substitutions below.
Run before any fix, it found the control character within seconds: a binary
map key `\xff\x16…` is decoded lossily to `\u{FFFD}\u{16}…`, and the XML writer
emitted it raw.

Decided against the reference:

- **Non-finite real → `0`, in both textual writers** (`textual_real` in
  `sl-llsd/src/value.rs`). The reference writes the C++ stream's `nan` / `inf`
  into both forms. Its notation reader refuses that, so the whole document is
  lost. Its XML reader (`llsd::string_to_real`) reads `nan` as `0`. Writing `0`
  keeps the document readable and gives the value the reference's XML path
  ends with. Our XML reader now also reads `NaN`, `inf` and an overflowing
  `1e999` (which Rust's `f64` parser accepts) as `0`, so no value read from a
  textual form is one that form's writer cannot write.
- **A character XML 1.0 forbids → `?`** in `push_escaped`. This is the
  reference's `escapeString` substitute. Its test is `*it < 20` where it means
  `0x20`, so it writes U+0014 to U+001F raw; ours substitutes the whole C0
  range except tab, newline and carriage return, plus U+FFFE / U+FFFF. Not even
  a character reference can name these. `push_escaped` is shared, so the
  CAPS request bodies and the XML-RPC login writer get the same fix.
- **A value nested to the limit** — a third case, found by reasoning about
  what the fuzzer cannot reach (it never grows 128 nested containers). Binary
  and notation accept `MAX_NESTING_DEPTH` (128) *containers*. The XML pre-scan
  counted every element against the same 128, including the `<llsd>` root and
  the scalar leaf, so the XML writing of such a value was refused on reading.
  `parse_llsd_xml` now scans with a limit of 128 + 2, and `node_to_llsd`
  truncates only containers past 128, as the other two forms do. (A document
  one container deeper is still refused.)

Both writers stay infallible: the reference substitutes rather than refuses,
and every caller (the settings and material assets included) goes through these
two functions, so there is no re-serialisation path left that writes an
unreadable document.

Regressions: `fuzz/regressions/llsd_cross/{control-character,non-finite-real,
nested-to-the-limit}`,
plus unit tests in `sl-llsd` (`value.rs`, `notation.rs`).

Not covered: `sl-object-asset`'s OpenSim object XML writer has its own
`push_escaped` (it imitates `XmlTextWriter`), which writes control characters
raw too. It is outside LLSD and was left alone.
