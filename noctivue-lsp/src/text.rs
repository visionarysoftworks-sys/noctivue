//! UTF-16 text indexing shared by every LSP position/range computation.
//!
//! LSP positions are line/character pairs where `character` counts UTF-16
//! code units (the default position encoding) - not bytes and not Unicode
//! scalar values: an emoji is two code units, `é` is one code unit but two
//! bytes, and a combining mark counts separately from its base. Feeding
//! those numbers to Rust string slicing either panics ("byte index is not a
//! char boundary") or silently drifts, so all conversions go through
//! [`LineIndex`].

use lsp_types::{Position, Range};

/// Byte offsets of every line start in a document.
///
/// Lines are terminated by `\n` only: LF and CRLF both split at the `\n`
/// (the `\r` stays at the end of the preceding line and is excluded from
/// that line's content), while a lone `\r` is *not* a line break. That
/// matches the rest of the server, which reads documents with `str::lines`
/// / `split('\n')` semantics.
pub struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    /// Index `text` by line. Always contains at least line 0 (offset 0),
    /// even for empty text.
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0usize];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self { line_starts }
    }

    /// Number of lines. Empty text is one line.
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte offset where `line` starts, or `None` when it is past the end.
    pub fn line_start(&self, line: usize) -> Option<usize> {
        self.line_starts.get(line).copied()
    }

    /// Byte offset just past the content of `line`, excluding the line
    /// terminator (`\n` or `\r\n`). `None` when `line` is past the end.
    pub fn line_content_end(&self, text: &str, line: usize) -> Option<usize> {
        let start = self.line_start(line)?;
        let end = match self.line_start(line + 1) {
            // `next - 1` is the '\n' that created the next line start.
            Some(next) => {
                let newline = next - 1;
                if newline > start && text.as_bytes().get(newline - 1) == Some(&b'\r') {
                    newline - 1
                } else {
                    newline
                }
            }
            None => text.len(),
        };
        Some(end)
    }

    /// UTF-16 length of `line`'s content, excluding the terminator. `0`
    /// when `line` is past the end.
    pub fn line_utf16_len(&self, text: &str, line: usize) -> u32 {
        let (Some(start), Some(end)) = (self.line_start(line), self.line_content_end(text, line))
        else {
            return 0;
        };
        utf16_len(&text[start..end])
    }

    /// Line containing `byte` (clamped to the text). Bytes inside a line
    /// terminator belong to the line they terminate.
    pub fn line_of(&self, byte: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= byte)
            .saturating_sub(1)
    }

    /// Convert an LSP position into a byte offset.
    ///
    /// - A line past the last line returns `None`; callers that can fall
    ///   back to "empty word" / "null" treat that as no position.
    /// - A column past the end of the line is clamped to the end of that
    ///   line's content (terminator excluded), which is how most clients
    ///   expect out-of-range columns to behave.
    /// - A column that lands inside a surrogate pair (only possible for a
    ///   character outside the BMP) rounds down to that character's start,
    ///   so the result is always a valid UTF-8 boundary.
    pub fn position_to_byte(&self, text: &str, position: Position) -> Option<usize> {
        let line = position.line as usize;
        if line >= self.line_count() {
            return None;
        }
        let start = self.line_start(line)?;
        let end = self.line_content_end(text, line)?;
        let target = position.character;
        let mut utf16 = 0u32;
        for (offset, ch) in text[start..end].char_indices() {
            if utf16 >= target {
                return Some(start + offset);
            }
            let next = utf16 + ch.len_utf16() as u32;
            if next > target {
                // Target is inside this character: round down.
                return Some(start + offset);
            }
            utf16 = next;
        }
        Some(end)
    }

    /// Convert a byte offset into an LSP position.
    ///
    /// Offsets past the end clamp to `text.len()`, and offsets inside a
    /// multi-byte character round down to its start, so any `usize` is
    /// accepted without panicking.
    pub fn byte_to_position(&self, text: &str, byte: usize) -> Position {
        let byte = floor_char_boundary(text, byte.min(text.len()));
        let line = self.line_of(byte);
        let start = self.line_start(line).unwrap_or(0);
        Position::new(line as u32, utf16_len(&text[start..byte]))
    }

    /// Convert a byte range into an LSP range (see [`byte_to_position`]).
    pub fn byte_range_to_range(&self, text: &str, start: usize, end: usize) -> Range {
        Range::new(
            self.byte_to_position(text, start),
            self.byte_to_position(text, end),
        )
    }
}

/// Length of `s` in UTF-16 code units (what LSP calls characters).
/// Surrogate pairs count as 2, combining marks as their own unit.
pub fn utf16_len(s: &str) -> u32 {
    s.chars().map(|c| c.len_utf16() as u32).sum()
}

/// Largest char boundary at or below `byte` (already clamped to the text).
fn floor_char_boundary(text: &str, mut byte: usize) -> usize {
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(line: u32, character: u32) -> Position {
        Position::new(line, character)
    }

    #[test]
    fn ascii_offsets_are_identity() {
        let text = "abc\ndef\n";
        let index = LineIndex::new(text);
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.position_to_byte(text, pos(0, 0)), Some(0));
        assert_eq!(index.position_to_byte(text, pos(0, 2)), Some(2));
        assert_eq!(index.position_to_byte(text, pos(1, 0)), Some(4));
        assert_eq!(index.position_to_byte(text, pos(1, 3)), Some(7));
        assert_eq!(index.position_to_byte(text, pos(2, 0)), Some(8));
        assert_eq!(index.byte_to_position(text, 2), pos(0, 2));
        assert_eq!(index.byte_to_position(text, 5), pos(1, 1));
        assert_eq!(index.byte_to_position(text, text.len()), pos(2, 0));
    }

    #[test]
    fn cafe_is_one_utf16_unit_but_two_bytes() {
        let text = "café";
        let index = LineIndex::new(text);
        assert_eq!(utf16_len(text), 4);
        assert_eq!(text.len(), 5);
        // Column 3 is the start of é, column 4 is past it.
        assert_eq!(index.position_to_byte(text, pos(0, 3)), Some(3));
        assert_eq!(index.position_to_byte(text, pos(0, 4)), Some(5));
        assert_eq!(
            index.byte_range_to_range(text, 3, 5),
            Range::new(pos(0, 3), pos(0, 4))
        );
    }

    #[test]
    fn emoji_counts_as_two_utf16_units() {
        let text = "a😀b";
        let index = LineIndex::new(text);
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!(utf16_len(text), 4);
        assert_eq!(index.position_to_byte(text, pos(0, 1)), Some(1));
        // Column 2 is inside the surrogate pair: round down to its start.
        assert_eq!(index.position_to_byte(text, pos(0, 2)), Some(1));
        assert_eq!(index.position_to_byte(text, pos(0, 3)), Some(5));
        assert_eq!(index.position_to_byte(text, pos(0, 4)), Some(6));
    }

    #[test]
    fn combining_marks_count_separately() {
        let text = "e\u{0301}";
        let index = LineIndex::new(text);
        assert_eq!(utf16_len(text), 2);
        assert_eq!(text.len(), 3);
        assert_eq!(index.position_to_byte(text, pos(0, 1)), Some(1));
        assert_eq!(index.position_to_byte(text, pos(0, 2)), Some(3));
        assert_eq!(index.byte_to_position(text, 3), pos(0, 2));
    }

    #[test]
    fn crlf_lines_exclude_the_terminator() {
        let text = "ab\r\ncd\r\n";
        let index = LineIndex::new(text);
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.line_content_end(text, 0), Some(2));
        assert_eq!(index.line_utf16_len(text, 0), 2);
        assert_eq!(index.position_to_byte(text, pos(0, 2)), Some(2));
        assert_eq!(index.position_to_byte(text, pos(1, 0)), Some(4));
        assert_eq!(index.byte_to_position(text, 4), pos(1, 0));
        assert_eq!(index.byte_to_position(text, text.len()), pos(2, 0));
    }

    #[test]
    fn lone_cr_is_not_a_line_break() {
        let text = "a\rb";
        let index = LineIndex::new(text);
        assert_eq!(index.line_count(), 1);
        assert_eq!(index.line_utf16_len(text, 0), 3);
    }

    #[test]
    fn empty_text_has_one_empty_line() {
        let text = "";
        let index = LineIndex::new(text);
        assert_eq!(index.line_count(), 1);
        assert_eq!(index.position_to_byte(text, pos(0, 0)), Some(0));
        assert_eq!(index.position_to_byte(text, pos(0, 5)), Some(0));
        assert_eq!(index.position_to_byte(text, pos(1, 0)), None);
        assert_eq!(index.byte_to_position(text, 0), pos(0, 0));
        assert_eq!(
            index.byte_range_to_range(text, 0, 0),
            Range::new(pos(0, 0), pos(0, 0))
        );
    }

    #[test]
    fn positions_past_the_end_clamp() {
        let text = "abc\ndef";
        let index = LineIndex::new(text);
        assert_eq!(index.position_to_byte(text, pos(0, 99)), Some(3));
        assert_eq!(index.position_to_byte(text, pos(1, 99)), Some(7));
        assert_eq!(index.position_to_byte(text, pos(9, 0)), None);
        assert_eq!(index.byte_to_position(text, 999), pos(1, 3));
    }

    #[test]
    fn bytes_inside_multibyte_chars_round_down() {
        let text = "é";
        let index = LineIndex::new(text);
        assert_eq!(index.byte_to_position(text, 1), pos(0, 0));
        assert_eq!(index.byte_to_position(text, 2), pos(0, 1));
    }
}
