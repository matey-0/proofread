//! Conversions between UTF-8 byte offsets, Unicode scalar (char) indices,
//! line/column spans and UTF-16 code unit offsets.
//!
//! Everything that crosses the Rust/JS boundary uses UTF-16 code unit offsets
//! because that is what JavaScript strings and CodeMirror use.

/// Convert a UTF-8 byte offset into `text` to a UTF-16 code unit offset.
///
/// Out-of-range offsets clamp to the end of the text. Offsets that land inside
/// a multi-byte character snap down to that character's first byte.
pub fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    let mut offset = byte_offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    text[..offset].chars().map(char::len_utf16).sum()
}

/// Convert a UTF-16 code unit offset into `text` to a UTF-8 byte offset.
///
/// Out-of-range offsets clamp to the end of the text. Offsets that land in the
/// middle of a surrogate pair snap down to the start of that character.
pub fn utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    for (byte_index, ch) in text.char_indices() {
        if utf16_offset <= units {
            return byte_index;
        }
        let next = units + ch.len_utf16();
        if utf16_offset < next {
            return byte_index;
        }
        units = next;
    }
    text.len()
}

/// Precomputed mapping from character and line positions to UTF-16 offsets.
#[derive(Debug, Clone)]
pub struct OffsetIndex {
    /// `char_to_utf16[i]` is the UTF-16 offset of the `i`-th character.
    /// The final entry is the total UTF-16 length of the text.
    char_to_utf16: Vec<usize>,
    /// Character index range `(start, end)` of each line, excluding the line
    /// ending. The vector always has at least one entry.
    lines: Vec<(usize, usize)>,
}

impl OffsetIndex {
    pub fn new(text: &str) -> Self {
        let mut char_to_utf16 = Vec::with_capacity(text.chars().count() + 1);
        let mut lines = Vec::new();
        let mut line_start = 0usize;
        let mut utf16 = 0usize;
        let mut char_index = 0usize;
        let mut prev_char: Option<char> = None;

        for ch in text.chars() {
            char_to_utf16.push(utf16);
            if ch == '\n' {
                let mut line_end = char_index;
                if prev_char == Some('\r') && line_end > line_start {
                    line_end -= 1;
                }
                lines.push((line_start, line_end));
                line_start = char_index + 1;
            }
            utf16 += ch.len_utf16();
            prev_char = Some(ch);
            char_index += 1;
        }

        let mut last_end = char_index;
        if prev_char == Some('\r') && last_end > line_start {
            last_end -= 1;
        }
        lines.push((line_start, last_end));
        char_to_utf16.push(utf16);

        Self {
            char_to_utf16,
            lines,
        }
    }

    pub fn char_count(&self) -> usize {
        self.char_to_utf16.len() - 1
    }

    pub fn utf16_len(&self) -> usize {
        *self.char_to_utf16.last().unwrap_or(&0)
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Map a character index to a UTF-16 code unit offset, clamping to the end.
    pub fn char_to_utf16(&self, char_offset: usize) -> usize {
        let index = char_offset.min(self.char_count());
        self.char_to_utf16[index]
    }

    /// Map an exclusive character range to an exclusive UTF-16 range.
    pub fn utf16_range_from_char(&self, start_char: usize, end_char: usize) -> (usize, usize) {
        let char_count = self.char_count();
        let start = start_char.min(char_count);
        let end = end_char.min(char_count).max(start);
        (self.char_to_utf16[start], self.char_to_utf16[end])
    }

    /// Convert Vale's 1-based line and 1-based inclusive column span into a
    /// UTF-16 `(start, end)` range where `end` is exclusive.
    ///
    /// Vale reports `Span` as `[startColumn, endColumn]` with both ends
    /// inclusive and columns counted in Unicode scalar values.
    pub fn utf16_range_from_line_span(
        &self,
        line: usize,
        start_col: usize,
        end_col: usize,
    ) -> Option<(usize, usize)> {
        if line == 0 || line > self.lines.len() {
            return None;
        }
        let (line_start, line_end) = self.lines[line - 1];
        let line_len = line_end - line_start;
        let start_local = start_col.saturating_sub(1).min(line_len);
        let end_local = end_col.min(line_len).max(start_local);
        let start_char = line_start + start_local;
        let end_char = line_start + end_local;
        Some((self.char_to_utf16[start_char], self.char_to_utf16[end_char]))
    }
}

/// Convenience wrapper around [`OffsetIndex::utf16_range_from_line_span`].
pub fn utf16_range_from_line_span(
    text: &str,
    line: usize,
    start_col: usize,
    end_col: usize,
) -> Option<(usize, usize)> {
    OffsetIndex::new(text).utf16_range_from_line_span(line, start_col, end_col)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &str = "a😀e\u{0301}’—b";

    #[test]
    fn byte_offsets_convert_to_utf16() {
        // 'a' (1 byte, 1 unit), '😀' (4 bytes, 2 units), 'e' (1,1),
        // combining acute (2,1), '’' (3,1), '—' (3,1), 'b' (1,1).
        let cases = [
            (0, 0),
            (1, 1),
            (5, 3),
            (6, 4),
            (8, 5),
            (11, 6),
            (14, 7),
            (15, 8),
            // Inside multi-byte characters: snap down to the character start.
            (2, 1),
            (7, 4),
            (9, 5),
            (12, 6),
            // Out of range: clamp.
            (999, 8),
        ];
        for (byte, expected) in cases {
            assert_eq!(byte_to_utf16(MIXED, byte), expected, "byte {byte}");
        }
    }

    #[test]
    fn utf16_offsets_convert_to_bytes() {
        let cases = [
            (0, 0),
            (1, 1),
            (3, 5),
            (4, 6),
            (5, 8),
            (6, 11),
            (7, 14),
            (8, 15),
            // Inside the emoji surrogate pair: snap down to its start.
            (2, 1),
            // Out of range: clamp.
            (999, 15),
        ];
        for (utf16, expected) in cases {
            assert_eq!(utf16_to_byte(MIXED, utf16), expected, "utf16 {utf16}");
        }
    }

    #[test]
    fn character_boundaries_roundtrip() {
        let mut utf16 = 0usize;
        for (byte, ch) in MIXED.char_indices() {
            assert_eq!(byte_to_utf16(MIXED, byte), utf16);
            assert_eq!(utf16_to_byte(MIXED, utf16), byte);
            utf16 += ch.len_utf16();
        }
        assert_eq!(byte_to_utf16(MIXED, MIXED.len()), utf16);
        assert_eq!(utf16_to_byte(MIXED, utf16), MIXED.len());
        assert_eq!(utf16, MIXED.encode_utf16().count());
    }

    #[test]
    fn char_indices_map_to_utf16() {
        let index = OffsetIndex::new(MIXED);
        let expected = [0usize, 1, 3, 4, 5, 6, 7, 8];
        assert_eq!(index.char_count(), 7);
        assert_eq!(index.utf16_len(), 8);
        for (char_index, want) in expected.iter().enumerate() {
            assert_eq!(index.char_to_utf16(char_index), *want);
        }

        assert_eq!(index.utf16_range_from_char(0, 2), (0, 3)); // a😀
        assert_eq!(index.utf16_range_from_char(1, 2), (1, 3)); // 😀
        assert_eq!(index.utf16_range_from_char(4, 6), (5, 7)); // ’—
        assert_eq!(index.utf16_range_from_char(5, 2), (6, 6)); // reversed clamps
        assert_eq!(index.utf16_range_from_char(99, 200), (8, 8));
    }

    #[test]
    fn line_spans_match_vale_semantics() {
        // Verified against `vale --output=JSON`: columns are 1-based and both
        // ends are inclusive, counted in Unicode scalar values.
        let emoji_line = "😀😀 apples, pears and bananas.";
        assert_eq!(
            utf16_range_from_line_span(emoji_line, 1, 4, 28),
            Some((5, 30))
        );
        let utf16: Vec<u16> = emoji_line.encode_utf16().collect();
        let slice = String::from_utf16(&utf16[5..30]).unwrap();
        assert_eq!(slice, "apples, pears and bananas");

        // Combining mark: "e" + U+0301 counts as two columns for Vale.
        let combining_line = "e\u{0301} apples, pears and bananas.";
        assert_eq!(
            utf16_range_from_line_span(combining_line, 1, 4, 28),
            Some((3, 28))
        );

        let text = "first\n😀 second\r\nthird";
        let index = OffsetIndex::new(text);
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.utf16_range_from_line_span(2, 3, 8), Some((9, 15)));
        assert_eq!(index.utf16_range_from_line_span(2, 1, 999), Some((6, 15)));
        assert_eq!(index.utf16_range_from_line_span(3, 1, 5), Some((17, 22)));
        assert_eq!(index.utf16_range_from_line_span(0, 1, 1), None);
        assert_eq!(index.utf16_range_from_line_span(4, 1, 1), None);

        let empty = OffsetIndex::new("");
        assert_eq!(empty.line_count(), 1);
        assert_eq!(empty.utf16_range_from_line_span(1, 1, 1), Some((0, 0)));
    }

    #[test]
    fn sample_fixtures_roundtrip() {
        let fixtures = [
            ("sample1", include_str!("../../samples/sample1.txt")),
            ("sample2", include_str!("../../samples/sample2.txt")),
            ("sample3", include_str!("../../samples/sample3.txt")),
        ];
        for (name, text) in fixtures {
            let index = OffsetIndex::new(text);
            let mut utf16 = 0usize;
            for (char_index, (byte_index, ch)) in text.char_indices().enumerate() {
                assert_eq!(index.char_to_utf16(char_index), utf16, "{name}");
                assert_eq!(byte_to_utf16(text, byte_index), utf16, "{name}");
                assert_eq!(utf16_to_byte(text, utf16), byte_index, "{name}");
                utf16 += ch.len_utf16();
            }
            assert_eq!(utf16, index.utf16_len(), "{name}");
            assert_eq!(utf16, text.encode_utf16().count(), "{name}");
        }

        let sample1 = include_str!("../../samples/sample1.txt");
        assert!(sample1.contains('’'));
        assert!(sample1.contains('—'));

        let apostrophe = sample1.find('’').unwrap();
        let before = sample1[..apostrophe]
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();
        assert_eq!(byte_to_utf16(sample1, apostrophe), before);
        assert_eq!(utf16_to_byte(sample1, before), apostrophe);

        let dash = sample1.find('—').unwrap();
        let dash_start = byte_to_utf16(sample1, dash);
        assert_eq!(
            byte_to_utf16(sample1, dash + '—'.len_utf8()),
            dash_start + 1
        );
    }
}
