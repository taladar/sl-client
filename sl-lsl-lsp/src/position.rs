//! Converting `sl-lsl`'s **byte spans** into LSP **positions**.
//!
//! Every node the parser builds carries a `Range<usize>` of *byte* offsets into
//! the source (see [`sl_lsl::ast`]). The Language Server Protocol speaks in
//! `(line, character)` [`Position`]s instead, and — the subtle part — the unit
//! of `character` is **not bytes**: it depends on the *position encoding* the
//! client and server negotiate at initialisation. The default every client must
//! support is UTF-16 (a character column counts UTF-16 code units, a legacy of
//! the protocol's JavaScript origins); a 3.17 client may also offer UTF-8 (byte
//! columns, the cheap case for us) or UTF-32 (Unicode scalar values).
//!
//! This module owns that conversion: a [`LineIndex`] precomputes each line's
//! start byte offset once, and [`LineIndex::position`] turns any byte offset
//! into the [`Position`] for a given [`PositionEncoding`]. A wrong encoding here
//! is not a crash but a silently misplaced squiggle or rename, so the counting
//! is done explicitly per encoding rather than assuming bytes == columns.

use lsp_types::{Position, PositionEncodingKind, Range};

/// The unit in which an LSP `character` column is counted — the negotiated
/// **position encoding**. UTF-16 is the protocol default every client supports;
/// UTF-8 (byte columns) and UTF-32 (scalar-value columns) are opt-in under LSP
/// 3.17's `general.positionEncodings` capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::module_name_repetitions,
    reason = "`PositionEncoding` names the protocol's own concept (a position encoding) and is \
              the established public type re-exported at the crate root; `position::Encoding` \
              would read worse at the call sites"
)]
pub enum PositionEncoding {
    /// Columns count UTF-8 bytes — the offset the parser already uses, so the
    /// conversion is a subtraction. Offered only when the client advertises it.
    Utf8,
    /// Columns count UTF-16 code units — the protocol's mandatory default, and
    /// the fallback when the client offers nothing else.
    #[default]
    Utf16,
    /// Columns count Unicode scalar values (`char`s).
    Utf32,
}

impl PositionEncoding {
    /// The [`PositionEncodingKind`] to advertise back to the client for this
    /// encoding.
    #[must_use]
    pub const fn to_kind(self) -> PositionEncodingKind {
        match self {
            Self::Utf8 => PositionEncodingKind::UTF8,
            Self::Utf16 => PositionEncodingKind::UTF16,
            Self::Utf32 => PositionEncodingKind::UTF32,
        }
    }

    /// Pick the encoding to use given the encodings a client advertises in its
    /// `general.positionEncodings` capability, preferring **UTF-8** (a byte
    /// column is what the parser already produces, so no re-counting) then
    /// **UTF-32**, and falling back to the mandatory **UTF-16** when the client
    /// offers none of them (or the capability is absent entirely).
    #[must_use]
    pub fn negotiate(client_encodings: Option<&[PositionEncodingKind]>) -> Self {
        let Some(encodings) = client_encodings else {
            return Self::Utf16;
        };
        if encodings.contains(&PositionEncodingKind::UTF8) {
            Self::Utf8
        } else if encodings.contains(&PositionEncodingKind::UTF32) {
            Self::Utf32
        } else {
            Self::Utf16
        }
    }
}

/// A precomputed map from **byte offset** to **line** for one document's text,
/// holding the byte offset at which each line begins (line 0 always starts at
/// byte 0). Built once per document edit; the per-lookup work is a binary search
/// plus a column count over the one line the offset falls on.
///
/// Lines end where the protocol says they do: at `\n`, at `\r\n`, and at a lone
/// `\r` — the three end-of-line sequences LSP requires client and server to
/// agree on. The terminator belongs to no column: a position cannot point
/// between a `\r` and its `\n`, and one past a line's text means the line's end,
/// before its terminator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    /// The byte offset at which each line starts, in ascending order. Always
    /// begins with `0`; a trailing line terminator yields one more entry than
    /// there are non-empty lines, which is what an offset at end-of-file needs.
    line_starts: Vec<usize>,
}

impl LineIndex {
    /// Build the index for `text`, recording the start of line 0 and the byte
    /// just past every line terminator (`\n`, `\r\n`, or a lone `\r`).
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0_usize];
        let mut bytes = text.bytes().enumerate().peekable();
        while let Some((offset, byte)) = bytes.next() {
            // The next line starts one byte past the terminator. `offset` is a
            // valid index, so `offset + 1` cannot overflow `usize`. A `\r`
            // followed by `\n` is one terminator, ended by that `\n`.
            let ends_line = match byte {
                b'\n' => true,
                b'\r' => bytes.peek().is_none_or(|&(_, next)| next != b'\n'),
                _ => false,
            };
            if ends_line {
                line_starts.push(offset.saturating_add(1));
            }
        }
        Self { line_starts }
    }

    /// The byte offset at which the text of `line` ends: where its terminator
    /// begins, or `text.len()` for a last line with no terminator. `None` for a
    /// line past the end of the document.
    #[must_use]
    fn line_text_end(&self, text: &str, line: usize) -> Option<usize> {
        let line_start = *self.line_starts.get(line)?;
        let next_start = self
            .line_starts
            .get(line.saturating_add(1))
            .copied()
            .unwrap_or(text.len());
        let line_text = text.get(line_start..next_start).unwrap_or("");
        let text_len = line_text.trim_end_matches(['\n', '\r']).len();
        Some(line_start.saturating_add(text_len))
    }

    /// The zero-based line number the byte `offset` falls on: the index of the
    /// last line start that is `<= offset`.
    #[must_use]
    fn line_of(&self, offset: usize) -> usize {
        // `partition_point` gives the count of starts `<= offset`; subtracting
        // one yields that line's index. The vector always holds `0` first, and
        // every offset is `>= 0`, so the count is at least one and the
        // saturating subtraction never underflows.
        self.line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    /// The [`Position`] of byte `offset` within `text` under `encoding`.
    ///
    /// `text` must be the same string the index was built from; the line is
    /// found from the precomputed starts and the column is counted from that
    /// line's start to `offset` in the encoding's unit.
    ///
    /// An `offset` that is not a valid position clamps rather than misplacing
    /// the column: past the end of `text` it is the end of the document, inside
    /// a multi-byte character it is that character's start, and inside a line's
    /// terminator (between a `\r` and its `\n`) it is the end of the line's text.
    #[must_use]
    pub fn position(&self, text: &str, offset: usize, encoding: PositionEncoding) -> Position {
        let mut offset = text.floor_char_boundary(offset);
        let line = self.line_of(offset);
        let line_start = self.line_starts.get(line).copied().unwrap_or(0);
        if let Some(text_end) = self.line_text_end(text, line) {
            offset = offset.min(text_end);
        }
        // Both bounds are char boundaries within `text`, so `get` cannot fail;
        // an empty column is the harmless fallback were that ever not so.
        let prefix = text.get(line_start..offset).unwrap_or("");
        let character = column_of(prefix, encoding);
        Position {
            line: clamp_u32(line),
            character: clamp_u32(character),
        }
    }

    /// The LSP [`Range`] spanning the byte range `span` within `text`.
    #[must_use]
    pub fn range(
        &self,
        text: &str,
        span: core::ops::Range<usize>,
        encoding: PositionEncoding,
    ) -> Range {
        Range {
            start: self.position(text, span.start, encoding),
            end: self.position(text, span.end, encoding),
        }
    }

    /// The **byte offset** within `text` of an LSP [`Position`] under `encoding` —
    /// the inverse of [`position`](Self::position), which every cursor-driven
    /// request (hover, go-to-definition, completion) needs to turn the client's
    /// `(line, character)` back into the byte offset the parse tree is spanned in.
    ///
    /// `text` must be the string the index was built from. A position past the
    /// end of its line clamps to the end of the line's text (before its `\n`,
    /// `\r\n` or `\r`), and a line past the end of the document clamps to
    /// `text.len()`. A column that falls inside a character — between the two
    /// UTF-16 units of a surrogate pair, or among the bytes of a multi-byte
    /// character under UTF-8 — resolves to that character's start. So an
    /// out-of-range cursor never panics, and never resolves past the column it
    /// names.
    #[must_use]
    pub fn offset_at(&self, text: &str, position: Position, encoding: PositionEncoding) -> usize {
        let line = usize::try_from(position.line).unwrap_or(usize::MAX);
        let (Some(&line_start), Some(text_end)) =
            (self.line_starts.get(line), self.line_text_end(text, line))
        else {
            return text.len();
        };
        let line_text = text.get(line_start..text_end).unwrap_or("");
        let target = usize::try_from(position.character).unwrap_or(usize::MAX);
        let mut column = 0_usize;
        for (byte_offset, ch) in line_text.char_indices() {
            let next = column.saturating_add(column_width(ch, encoding));
            // `target` lies at this character's start or inside it: either way
            // the character's start is the byte it names.
            if next > target {
                return line_start.saturating_add(byte_offset);
            }
            column = next;
        }
        text_end
    }
}

/// The column of the end of `prefix` (the text from a line's start up to the
/// target offset), counted in `encoding`'s unit.
#[must_use]
fn column_of(prefix: &str, encoding: PositionEncoding) -> usize {
    prefix.chars().map(|ch| column_width(ch, encoding)).sum()
}

/// How many columns `ch` occupies in `encoding`'s unit: its UTF-8 byte length,
/// its UTF-16 code-unit count, or one scalar value.
#[must_use]
const fn column_width(ch: char, encoding: PositionEncoding) -> usize {
    match encoding {
        PositionEncoding::Utf8 => ch.len_utf8(),
        PositionEncoding::Utf16 => ch.len_utf16(),
        PositionEncoding::Utf32 => 1,
    }
}

/// Narrow a `usize` line/column count to the `u32` the LSP [`Position`] uses,
/// saturating at [`u32::MAX`] rather than wrapping — a document with more than
/// four billion lines is not a real editing session, and a saturated value is a
/// harmless clamp to the document end.
#[must_use]
fn clamp_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{LineIndex, PositionEncoding};
    use lsp_types::{Position, PositionEncodingKind};

    /// An ASCII document counts identical columns in every encoding: byte,
    /// UTF-16 and UTF-32 units all coincide for ASCII.
    #[test]
    fn ascii_positions_agree_across_encodings() {
        let text = "integer x;\ndefault {}\n";
        let index = LineIndex::new(text);
        // The `x` is at byte 8 on line 0.
        let offset = 8;
        for encoding in [
            PositionEncoding::Utf8,
            PositionEncoding::Utf16,
            PositionEncoding::Utf32,
        ] {
            assert_eq!(
                index.position(text, offset, encoding),
                Position {
                    line: 0,
                    character: 8
                }
            );
        }
        // The `default` keyword starts line 1 at column 0.
        assert_eq!(
            index.position(text, 11, PositionEncoding::Utf16),
            Position {
                line: 1,
                character: 0
            }
        );
    }

    /// A non-ASCII character makes the encodings diverge: a `😀` (a single
    /// scalar value, two UTF-16 code units, four UTF-8 bytes) shifts the column
    /// of the text after it differently per encoding.
    #[test]
    fn multibyte_columns_differ_by_encoding() {
        // `"😀"` in an LSL string, then `;` — the `;` sits after the emoji.
        let text = "string s = \"😀\";";
        let index = LineIndex::new(text);
        // Byte offset of the closing `"`: 11 bytes of `string s = "`, plus 4
        // bytes for the emoji, is byte 15; the `;` follows at 16.
        let semicolon = 16;
        assert_eq!(
            index.position(text, semicolon, PositionEncoding::Utf8),
            Position {
                line: 0,
                character: 16
            }
        );
        // UTF-16: the emoji is two units, so four bytes count as two columns —
        // the `;` is two columns earlier than its byte offset.
        assert_eq!(
            index.position(text, semicolon, PositionEncoding::Utf16),
            Position {
                line: 0,
                character: 14
            }
        );
        // UTF-32: the emoji is one scalar value, so the `;` is three columns
        // earlier than its byte offset.
        assert_eq!(
            index.position(text, semicolon, PositionEncoding::Utf32),
            Position {
                line: 0,
                character: 13
            }
        );
    }

    /// An offset at end-of-file (past a trailing newline) resolves to the start
    /// of the final empty line rather than panicking.
    #[test]
    fn end_of_file_offset_is_last_line() {
        let text = "default {}\n";
        let index = LineIndex::new(text);
        assert_eq!(
            index.position(text, text.len(), PositionEncoding::Utf16),
            Position {
                line: 1,
                character: 0
            }
        );
    }

    /// Every negotiable encoding, for the tests that must hold under each.
    const ENCODINGS: [PositionEncoding; 3] = [
        PositionEncoding::Utf8,
        PositionEncoding::Utf16,
        PositionEncoding::Utf32,
    ];

    /// A document mixing every kind of line and character the conversion has to
    /// count differently: an astral emoji (four bytes, two UTF-16 units, one
    /// scalar), BMP characters of two and three bytes (one UTF-16 unit each), and
    /// lines ended by `\r\n`, a lone `\r`, `\n`, plus an empty line and a last
    /// line with no terminator.
    const MIXED: &str = "string s = \"😀é\";\r\ninteger 中 = 1;\rfloat f;\n\r\ndefault { state_entry() { llSay(0, \"👋🏽\"); } }";

    /// The text of each line of [`MIXED`], without its terminator.
    const MIXED_LINES: [&str; 5] = [
        "string s = \"😀é\";",
        "integer 中 = 1;",
        "float f;",
        "",
        "default { state_entry() { llSay(0, \"👋🏽\"); } }",
    ];

    /// [`MIXED_LINES`] is what a line split of [`MIXED`] by every protocol line
    /// terminator yields, so the round-trip test walks the lines the index sees.
    #[test]
    fn mixed_lines_match_the_document() {
        let joined = MIXED.replace("\r\n", "\n").replace('\r', "\n");
        assert_eq!(joined.split('\n').collect::<Vec<_>>(), MIXED_LINES);
    }

    /// A [`Position`] from its line and character.
    const fn at(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    /// Converting a byte offset to a position and back gives the offset again,
    /// for every char boundary of [`MIXED`] under every encoding — except the
    /// boundary between a `\r` and its `\n`, which no position can name and
    /// which reads as the end of its line instead.
    #[test]
    fn offset_position_offset_round_trips() {
        let index = LineIndex::new(MIXED);
        for encoding in ENCODINGS {
            for offset in (0..=MIXED.len()).filter(|&off| MIXED.is_char_boundary(off)) {
                let position = index.position(MIXED, offset, encoding);
                let back = index.offset_at(MIXED, position, encoding);
                let inside_crlf = MIXED.get(..offset).is_some_and(|s| s.ends_with('\r'))
                    && MIXED.get(offset..).is_some_and(|s| s.starts_with('\n'));
                let want = if inside_crlf {
                    offset.saturating_sub(1)
                } else {
                    offset
                };
                assert_eq!(
                    back, want,
                    "offset {offset} under {encoding:?} went to {position:?}"
                );
            }
        }
    }

    /// The other direction: every position naming a character start or a line's
    /// end converts to an offset and back unchanged, under every encoding.
    #[test]
    fn position_offset_position_round_trips() {
        let index = LineIndex::new(MIXED);
        for encoding in ENCODINGS {
            for (line, text) in MIXED_LINES.into_iter().enumerate() {
                let line = u32::try_from(line).unwrap_or(u32::MAX);
                let mut column = 0_usize;
                let columns = text
                    .chars()
                    .map(|ch| {
                        let start = column;
                        column = column.saturating_add(super::column_width(ch, encoding));
                        start
                    })
                    .collect::<Vec<_>>();
                for character in columns.into_iter().chain([column]) {
                    let position = at(line, u32::try_from(character).unwrap_or(u32::MAX));
                    let offset = index.offset_at(MIXED, position, encoding);
                    assert_eq!(
                        index.position(MIXED, offset, encoding),
                        position,
                        "{position:?} under {encoding:?} went to byte {offset}"
                    );
                }
            }
        }
    }

    /// `\n`, `\r\n` and a lone `\r` each end exactly one line, as the protocol
    /// requires; a `\r\n` is not two line breaks.
    #[test]
    fn every_protocol_line_terminator_ends_one_line() {
        let text = "a\nb\r\nc\rd";
        let index = LineIndex::new(text);
        for (offset, want) in [(0, at(0, 0)), (2, at(1, 0)), (5, at(2, 0)), (7, at(3, 0))] {
            assert_eq!(index.position(text, offset, PositionEncoding::Utf16), want);
        }
        assert_eq!(index.offset_at(text, at(3, 0), PositionEncoding::Utf16), 7);
    }

    /// A character past the end of its line clamps to the end of the line's
    /// text — before the terminator, whichever it is — and on the last line to
    /// the end of the document.
    #[test]
    fn character_past_line_end_clamps_before_the_terminator() {
        let text = "ab\ncd\r\nef\rgh";
        let index = LineIndex::new(text);
        for encoding in ENCODINGS {
            for (line, want) in [(0, 2), (1, 5), (2, 9), (3, text.len())] {
                assert_eq!(
                    index.offset_at(text, at(line, 99), encoding),
                    want,
                    "line {line} under {encoding:?}"
                );
                assert_eq!(index.offset_at(text, at(line, u32::MAX), encoding), want);
            }
        }
    }

    /// A line past the end of the document clamps to the document's end.
    #[test]
    fn line_past_end_of_file_clamps_to_text_end() {
        let text = "default {}\n";
        let index = LineIndex::new(text);
        for encoding in ENCODINGS {
            assert_eq!(index.offset_at(text, at(2, 0), encoding), text.len());
            assert_eq!(
                index.offset_at(text, at(u32::MAX, u32::MAX), encoding),
                text.len()
            );
        }
        // Line 1 is the empty line after the trailing newline: it exists.
        assert_eq!(
            index.offset_at(text, at(1, 5), PositionEncoding::Utf16),
            text.len()
        );
    }

    /// A column inside a character — between the two UTF-16 units of a
    /// surrogate pair, or among the bytes of a multi-byte character under UTF-8 —
    /// resolves to that character's start, never past the column named.
    #[test]
    fn column_inside_a_character_resolves_to_its_start() {
        // `x` at byte 0, the emoji at bytes 1..5, `é` at 5..7, `y` at 7.
        let text = "x😀éy";
        let index = LineIndex::new(text);
        // UTF-16: the emoji occupies columns 1 and 2; column 2 is its low half.
        assert_eq!(index.offset_at(text, at(0, 2), PositionEncoding::Utf16), 1);
        assert_eq!(index.offset_at(text, at(0, 3), PositionEncoding::Utf16), 5);
        // UTF-8: columns 2 to 4 are the emoji's continuation bytes, 6 is `é`'s.
        for character in 2..=4 {
            assert_eq!(
                index.offset_at(text, at(0, character), PositionEncoding::Utf8),
                1
            );
        }
        assert_eq!(index.offset_at(text, at(0, 6), PositionEncoding::Utf8), 5);
        assert_eq!(index.offset_at(text, at(0, 7), PositionEncoding::Utf8), 7);
    }

    /// An offset that names no position clamps instead of reading as column 0:
    /// one inside a multi-byte character is that character's start, one past
    /// the end of the text is the document's end.
    #[test]
    fn position_of_an_invalid_offset_clamps() {
        let text = "ab\nx😀y";
        let index = LineIndex::new(text);
        // Bytes 5..8 are inside the emoji, which starts at byte 4 (column 1).
        for offset in 5..8 {
            assert_eq!(
                index.position(text, offset, PositionEncoding::Utf16),
                at(1, 1)
            );
        }
        assert_eq!(
            index.position(text, text.len().saturating_add(10), PositionEncoding::Utf16),
            at(1, 4)
        );
    }

    /// Encoding negotiation prefers UTF-8, then UTF-32, and falls back to UTF-16
    /// when the client advertises neither or nothing at all.
    #[test]
    fn negotiation_prefers_utf8_then_utf32_then_utf16() {
        assert_eq!(
            PositionEncoding::negotiate(Some(&[
                PositionEncodingKind::UTF16,
                PositionEncodingKind::UTF8,
            ])),
            PositionEncoding::Utf8
        );
        assert_eq!(
            PositionEncoding::negotiate(Some(&[
                PositionEncodingKind::UTF16,
                PositionEncodingKind::UTF32,
            ])),
            PositionEncoding::Utf32
        );
        assert_eq!(
            PositionEncoding::negotiate(Some(&[PositionEncodingKind::UTF16])),
            PositionEncoding::Utf16
        );
        assert_eq!(PositionEncoding::negotiate(None), PositionEncoding::Utf16);
    }
}
