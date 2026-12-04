---
id: viewer-audit-lsp-position-roundtrip
title: The LSP position-to-byte direction has zero tests
topic: viewer
status: done
origin: static code audit (2026-08-26)
points: 3
---

Context: [context/viewer.md](../context/viewer.md).

`sl-lsl-lsp/src/position.rs:160` — `LineIndex::offset_at` has **no tests**,
while its inverse `position()` has four (including a multibyte emoji case).

`offset_at` is the direction every cursor request routes through —
`hover.rs:29`, `completion.rs:40`, `signature.rs:40`, `inlay.rs:41`, and
`navigate.rs:34`, `:56`, `:82`, `:159` — and LSP-position-to-byte is the classic
home of UTF-16-versus-byte bugs.

Missing:

- a round-trip property test asserting
  `offset_at(text, position(text, off, enc), enc) == off` for every char
  boundary of a document containing an emoji (2 UTF-16 units), a BMP non-ASCII
  char, and CRLF lines, across every negotiated encoding;
- clamping cases: a character past the line end, a line past EOF, a column
  landing inside a surrogate pair;
- a `tests/server.rs` case that opens a document with non-ASCII text and asks
  for hover or definition on a **later** line.

For the record, `sl-lsl`'s own coverage is strong and should be left alone —
`tests/lex.rs` (18) covers maximal munch, slash disambiguation, unterminated
string and block comment, and exact spans on char boundaries; `tests/parse.rs`
(30) covers error recovery specifically, including
`parser_never_panics_on_operator_soup` and
`deeply_nested_input_terminates_without_stack_overflow`; `tests/differential.rs`
runs a tailslide oracle over a committed corpus. The thin spots there are
`src/render.rs` (743 lines, 9 tests) and `src/syntax.rs` (323 lines, 1 test).

Perf note for the same file set: `sl-lsl-lsp/src/navigate.rs:35`, `:57`, `:82`,
`:159` each call `resolve(&document.parse().script, syntax)` from scratch, so
four requests on one cursor position re-walk the whole tree four times; nothing
caches the occurrence list on `Document`.

## Done (2026-12-04)

The tests found two real gaps, both fixed in `position.rs`:

- **Line ends.** `LineIndex` split lines only at `\n`, but LSP names `\n`,
  `\r\n` and a lone `\r` as the line ends client and server must agree on. A
  document with lone `\r`s had every later line misnumbered, and a character
  past the end of a `\r\n` line clamped to *after* the `\r`, a byte no
  position may name. Lines now end at all three, and a past-the-end character
  clamps to the end of the line's text, before its terminator.
- **Off-boundary input.** `position()` read an offset inside a multi-byte
  character, or past the end of the text, as column 0. It now floors to the
  character's start and clamps to the document's end. `offset_at` resolved a
  column inside a character (the low half of a surrogate pair, a UTF-8
  continuation byte) to the *next* character; it now resolves to that
  character's start, so it never lands past the column it was given.

Pinned by both round trips over every char boundary (and every character
start and line end) of a document mixing an astral emoji, two- and three-byte
BMP characters, `\r\n`, lone `\r`, `\n`, an empty line and an unterminated last
line, under all three encodings; by the clamping cases listed above; and by
`non_ascii_document_navigates_on_a_later_line_in_every_encoding` in
`tests/server.rs`, which negotiates each encoding and asks for definition and
hover on the last line of a non-ASCII `\r\n` document.

The perf note is done as well: `Document::occurrences` resolves the parse once
per version of the buffer, and the diagnostics push, hover and the four
navigation requests share it. An edit drops it, and `Server::set_syntax` drops
every open document's copy, since it was resolved against the old library
(`set_syntax_drops_each_documents_cached_resolution`).

`sl-lsl`'s thin spots (`render.rs`, `syntax.rs`) are recorded above for the
record only and were left alone.
