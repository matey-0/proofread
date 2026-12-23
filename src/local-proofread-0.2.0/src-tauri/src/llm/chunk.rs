//! Split long proofreading input into ~600-word chunks at paragraph
//! boundaries, preserving every byte of original whitespace when rejoining.
//!
//! The model sees each chunk without the leading/trailing whitespace that
//! separates it from the next chunk. Those exact separators are stored and put
//! back between the corrected chunk texts, so paragraph breaks, extra blank
//! lines, spaces and CRLF endings are never rewritten by chunking.

pub const TARGET_CHUNK_WORDS: usize = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Text sent to the model for this chunk.
    pub text: String,
    /// Exact original whitespace after this chunk (before the next chunk, or
    /// trailing whitespace for the final chunk).
    pub separator_after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkedText {
    /// Exact original whitespace before the first chunk.
    pub leading: String,
    pub chunks: Vec<Chunk>,
}

impl ChunkedText {
    /// Rejoin `corrected` (the cleaned replies for completed chunks) followed
    /// by `tail` (a streaming snapshot for the next chunk, or `""`).
    pub fn join_so_far(&self, corrected: &[String], tail: &str) -> String {
        let mut out = String::new();
        out.push_str(&self.leading);
        for (index, chunk) in self.chunks.iter().enumerate() {
            let Some(text) = corrected.get(index) else {
                break;
            };
            out.push_str(text);
            out.push_str(&chunk.separator_after);
        }
        out.push_str(tail);
        out
    }

    /// Rejoin all corrected chunk texts with the original whitespace.
    pub fn join_corrected(&self, corrected: &[String]) -> String {
        debug_assert_eq!(corrected.len(), self.chunks.len());
        self.join_so_far(corrected, "")
    }

    /// UTF-16 ranges of each chunk's text in the original input, matching the
    /// offsets used by diagnostics and the UI. Leading and separator
    /// whitespace are excluded.
    pub fn chunk_utf16_ranges(&self) -> Vec<(usize, usize)> {
        let mut cursor = self.leading.encode_utf16().count();
        let mut ranges = Vec::with_capacity(self.chunks.len());
        for chunk in &self.chunks {
            let length = chunk.text.encode_utf16().count();
            ranges.push((cursor, cursor + length));
            cursor += length + chunk.separator_after.encode_utf16().count();
        }
        ranges
    }
}

#[derive(Clone, Copy)]
enum Segment<'a> {
    Whitespace(&'a str),
    Text(&'a str),
}

fn segments(text: &str) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    let mut iter = text.char_indices().peekable();
    while let Some(&(start, ch)) = iter.peek() {
        let whitespace = ch.is_whitespace();
        let mut end = start + ch.len_utf8();
        iter.next();
        while let Some(&(index, next)) = iter.peek() {
            if next.is_whitespace() != whitespace {
                break;
            }
            end = index + next.len_utf8();
            iter.next();
        }
        let slice = &text[start..end];
        out.push(if whitespace {
            Segment::Whitespace(slice)
        } else {
            Segment::Text(slice)
        });
    }
    out
}

/// Split `text` into `(leading_whitespace, Vec<(body, separator_after)>)`.
///
/// `boundary(previous_body, whitespace)` decides whether a whitespace run
/// between two text runs separates units. Leading and trailing whitespace is
/// always moved into `leading` / the last unit's `separator_after`.
fn split_units<F>(text: &str, boundary: F) -> (String, Vec<(String, String)>)
where
    F: Fn(&str, &str) -> bool,
{
    let segs = segments(text);
    let mut leading = String::new();
    let mut units: Vec<(String, String)> = Vec::new();
    let mut current = String::new();
    let mut index = 0;
    if let Some(Segment::Whitespace(ws)) = segs.first() {
        leading.push_str(ws);
        index = 1;
    }

    while index < segs.len() {
        if let Segment::Text(part) = segs[index] {
            current.push_str(part);
            index += 1;
        }
        if index >= segs.len() {
            units.push((std::mem::take(&mut current), String::new()));
            break;
        }
        if let Segment::Whitespace(ws) = segs[index] {
            let is_last = index + 1 >= segs.len();
            if is_last || boundary(&current, ws) {
                units.push((std::mem::take(&mut current), ws.to_owned()));
            } else {
                current.push_str(ws);
            }
            index += 1;
        }
    }
    (leading, units)
}

fn newline_count(ws: &str) -> usize {
    let mut count = 0;
    let mut chars = ws.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\n' => count += 1,
            '\r' => {
                count += 1;
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            _ => {}
        }
    }
    count
}

fn ends_sentence(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|ch: char| {
        matches!(ch, '"' | '\'' | '”' | '’' | ')' | ']' | '}' | '»' | '*')
    });
    trimmed.ends_with(['.', '!', '?', '…'])
}

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Break one oversized paragraph at line, sentence or word boundaries,
/// preserving the exact whitespace in every separator.
fn atomize_body(body: &str, target: usize) -> Vec<(String, String)> {
    if word_count(body) <= target {
        return vec![(body.to_owned(), String::new())];
    }

    let boundaries: [&dyn Fn(&str, &str) -> bool; 3] = [
        &|_, ws| newline_count(ws) >= 1,
        &|before, _| ends_sentence(before),
        &|_, _| true,
    ];
    for boundary in boundaries {
        let pieces = split_units(body, boundary).1;
        if pieces.len() > 1 {
            let mut atoms = Vec::new();
            for (piece_body, piece_sep) in pieces {
                let mut sub = atomize_body(&piece_body, target);
                if let Some(last) = sub.last_mut() {
                    last.1 = piece_sep;
                }
                atoms.extend(sub);
            }
            return atoms;
        }
    }
    vec![(body.to_owned(), String::new())]
}

/// Split using the default ~600-word target.
pub fn split_text(text: &str) -> ChunkedText {
    split_text_with_target(text, TARGET_CHUNK_WORDS)
}

/// Split at paragraph boundaries into chunks of at most `target_words` words
/// where possible. A single oversized paragraph falls back to line, sentence
/// then word boundaries; a single oversized word remains one chunk.
pub fn split_text_with_target(text: &str, target_words: usize) -> ChunkedText {
    let target = target_words.max(1);
    let (leading, units) = split_units(text, |_, ws| newline_count(ws) >= 2);

    let mut atoms: Vec<(String, String)> = Vec::new();
    for (body, separator_after) in units {
        let mut sub = atomize_body(&body, target);
        if let Some(last) = sub.last_mut() {
            last.1 = separator_after;
        }
        atoms.extend(sub);
    }

    let mut chunks = Vec::new();
    let mut index = 0;
    while index < atoms.len() {
        let mut chunk_text = atoms[index].0.clone();
        let mut words = word_count(&atoms[index].0);
        let mut end = index;
        while end + 1 < atoms.len() {
            let next_words = word_count(&atoms[end + 1].0);
            if words + next_words > target {
                break;
            }
            chunk_text.push_str(&atoms[end].1);
            chunk_text.push_str(&atoms[end + 1].0);
            words += next_words;
            end += 1;
        }
        chunks.push(Chunk {
            text: chunk_text,
            separator_after: atoms[end].1.clone(),
        });
        index = end + 1;
    }

    ChunkedText { leading, chunks }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconstitute(chunked: &ChunkedText) -> String {
        let mut out = chunked.leading.clone();
        for chunk in &chunked.chunks {
            out.push_str(&chunk.text);
            out.push_str(&chunk.separator_after);
        }
        out
    }

    fn paragraph(words: usize, tag: &str) -> String {
        (0..words)
            .map(|index| {
                if index == 0 {
                    format!("{tag}start")
                } else {
                    format!("w{index}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn short_text_is_one_chunk_and_keeps_leading_and_trailing_whitespace() {
        let text = "  Hello world.\n\nSecond paragraph.\n";
        let chunked = split_text(text);
        assert_eq!(chunked.leading, "  ");
        assert_eq!(chunked.chunks.len(), 1);
        assert_eq!(chunked.chunks[0].text, "Hello world.\n\nSecond paragraph.");
        assert_eq!(chunked.chunks[0].separator_after, "\n");
        assert_eq!(reconstitute(&chunked), text);
    }

    #[test]
    fn whitespace_only_text_stays_in_leading() {
        let text = " \n\t\r\n ";
        let chunked = split_text(text);
        assert_eq!(chunked.leading, text);
        assert!(chunked.chunks.is_empty());
        assert_eq!(reconstitute(&chunked), text);
    }

    #[test]
    fn long_text_splits_at_paragraph_boundaries_near_target_words() {
        let paragraphs = [
            paragraph(250, "a"),
            paragraph(250, "b"),
            paragraph(250, "c"),
            paragraph(250, "d"),
        ];
        let separators = ["\r\n\r\n  ", "\n\n\n", "\n \n", "\r\n  "];
        let mut text = String::from("  \r\n");
        for (index, paragraph) in paragraphs.iter().enumerate() {
            text.push_str(paragraph);
            if let Some(separator) = separators.get(index) {
                text.push_str(separator);
            }
        }

        let chunked = split_text_with_target(&text, 600);
        assert_eq!(chunked.leading, "  \r\n");
        // 250 + 250 = 500 fits; adding the third would be 750.
        assert_eq!(chunked.chunks.len(), 2);
        assert_eq!(chunked.chunks[0].text.split_whitespace().count(), 500);
        assert_eq!(chunked.chunks[1].text.split_whitespace().count(), 500);
        assert_eq!(chunked.chunks[0].separator_after, "\n\n\n");
        assert_eq!(chunked.chunks[1].separator_after, "\r\n  ");
        assert!(chunked.chunks[0].text.starts_with("astart "));
        assert!(chunked.chunks[1].text.starts_with("cstart "));
        assert_eq!(reconstitute(&chunked), text);
    }

    #[test]
    fn chunk_utf16_ranges_match_original_text() {
        let text = "  😀 one\n\ntwo\n";
        let chunked = split_text_with_target(text, 2);
        assert_eq!(chunked.chunks.len(), 2);
        assert_eq!(chunked.chunk_utf16_ranges(), vec![(2, 8), (10, 13)]);
        let units: Vec<u16> = text.encode_utf16().collect();
        for (index, (start, end)) in chunked.chunk_utf16_ranges().into_iter().enumerate() {
            assert_eq!(
                String::from_utf16(&units[start..end]).unwrap(),
                chunked.chunks[index].text
            );
        }
    }

    #[test]
    fn exact_whitespace_between_chunks_is_used_when_joining() {
        let text = "  one\n\n\n  two\r\n\t \r\nthree\n";
        let chunked = split_text_with_target(text, 1);
        assert_eq!(reconstitute(&chunked), text);
        assert_eq!(chunked.chunks.len(), 3);
        assert_eq!(chunked.leading, "  ");
        assert_eq!(chunked.chunks[0].separator_after, "\n\n\n  ");
        assert_eq!(chunked.chunks[1].separator_after, "\r\n\t \r\n");
        assert_eq!(chunked.chunks[2].separator_after, "\n");

        let corrected = vec!["ONE".to_owned(), "TWO".to_owned(), "THREE".to_owned()];
        assert_eq!(
            chunked.join_corrected(&corrected),
            "  ONE\n\n\n  TWO\r\n\t \r\nTHREE\n"
        );
        assert_eq!(
            chunked.join_so_far(&corrected[..1], "tw"),
            "  ONE\n\n\n  tw"
        );
    }

    #[test]
    fn oversized_single_paragraph_falls_back_to_sentence_then_word_splits() {
        let sentence = "This sentence has seven words.";
        let body = std::iter::repeat_n(sentence, 100)
            .collect::<Vec<_>>()
            .join("  ");
        let text = format!("{body}\n\nShort.");
        let chunked = split_text_with_target(&text, 50);
        assert!(chunked.chunks.len() > 2);
        assert_eq!(reconstitute(&chunked), text);
        for chunk in &chunked.chunks[..chunked.chunks.len() - 1] {
            assert!(
                chunk.text.split_whitespace().count() <= 50,
                "{}",
                chunk.text
            );
        }
        assert!(
            chunked
                .chunks
                .iter()
                .all(|chunk| !chunk.text.contains('\n'))
        );

        let no_sentence_punctuation = std::iter::repeat_n("word", 130)
            .collect::<Vec<_>>()
            .join(" ");
        let words_only = split_text_with_target(&no_sentence_punctuation, 50);
        assert_eq!(words_only.chunks.len(), 3);
        assert_eq!(reconstitute(&words_only), no_sentence_punctuation);
        assert!(
            words_only
                .chunks
                .iter()
                .all(|chunk| chunk.text.split_whitespace().count() <= 50)
        );
    }

    #[test]
    fn single_huge_word_stays_in_one_chunk() {
        let word = "x".repeat(2000);
        let text = format!("{word}\n\nnext");
        let chunked = split_text_with_target(&text, 1);
        assert_eq!(chunked.chunks.len(), 2);
        assert_eq!(chunked.chunks[0].text, word);
        assert_eq!(chunked.chunks[0].separator_after, "\n\n");
        assert_eq!(chunked.chunks[1].text, "next");
        assert_eq!(reconstitute(&chunked), text);
    }
}
