//! Paragraph-preserving chunking for the Stage 3 chunked variants.
//!
//! Groups whole paragraphs up to a target word count, keeps every byte of
//! original whitespace in separators, and exposes capped read-only slices of
//! the immediate neighbouring paragraphs as context.

use std::ops::Range;

use proofread_lib::analysis::stats::split_sentences;

/// Recover exact byte ranges for each sentence produced by the app's
/// `split_sentences` without modifying the app crate.
pub fn sentence_byte_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;
    for sentence in split_sentences(text) {
        if sentence.is_empty() {
            continue;
        }
        if let Some(rel) = text[cursor..].find(&sentence) {
            let start = cursor + rel;
            let end = start + sentence.len();
            spans.push(start..end);
            cursor = end;
        }
    }
    spans
}

pub const DEFAULT_TARGET_WORDS: usize = 400;
pub const DEFAULT_CONTEXT_WORDS: usize = 120;
pub const DEFAULT_CONTEXT_SENTENCES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    pub body: String,
    pub separator_after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedText {
    pub leading: String,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperimentChunk {
    pub text: String,
    pub separator_after: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// UTF-16 range of `text` inside the original input.
    pub utf16_range: (usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkedExperiment {
    pub leading: String,
    pub chunks: Vec<ExperimentChunk>,
}

impl ChunkedExperiment {
    pub fn reconstitute(&self, corrected: &[String]) -> String {
        let mut out = self.leading.clone();
        for (chunk, text) in self.chunks.iter().zip(corrected) {
            out.push_str(text);
            out.push_str(&chunk.separator_after);
        }
        out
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

/// Split on blank-line boundaries (two or more newlines in a whitespace run)
/// while preserving the exact whitespace before, between and after paragraphs.
pub fn parse_paragraphs(text: &str) -> ParsedText {
    let segs = segments(text);
    let mut leading = String::new();
    let mut paragraphs: Vec<Paragraph> = Vec::new();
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
            paragraphs.push(Paragraph {
                body: std::mem::take(&mut current),
                separator_after: String::new(),
            });
            break;
        }
        if let Segment::Whitespace(ws) = segs[index] {
            let is_last = index + 1 >= segs.len();
            if is_last || newline_count(ws) >= 2 {
                paragraphs.push(Paragraph {
                    body: std::mem::take(&mut current),
                    separator_after: ws.to_owned(),
                });
            } else {
                current.push_str(ws);
            }
            index += 1;
        }
    }
    paragraphs.retain(|paragraph| !paragraph.body.is_empty());
    ParsedText {
        leading,
        paragraphs,
    }
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn take_last_words(text: &str, max_words: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        return text.trim().to_owned();
    }
    words[words.len() - max_words..].join(" ")
}

fn take_first_words(text: &str, max_words: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        return text.trim().to_owned();
    }
    words[..max_words].join(" ")
}

/// Cap a preceding neighbour paragraph to at most `max_sentences` trailing
/// sentences and `max_words` words so a huge adjacent paragraph cannot dwarf
/// the editable chunk.
pub fn cap_before_context(paragraph: &str, max_words: usize, max_sentences: usize) -> String {
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let max_words = max_words.max(1);
    let max_sentences = max_sentences.max(1);
    let spans = sentence_byte_spans(trimmed);
    if spans.is_empty() {
        return take_last_words(trimmed, max_words);
    }
    if spans.len() <= max_sentences && word_count(trimmed) <= max_words {
        return trimmed.to_owned();
    }

    let mut chosen_start = None;
    let mut total_words = 0usize;
    let mut count = 0usize;
    for span in spans.iter().rev() {
        let slice = trimmed[span.clone()].trim();
        let words = word_count(slice);
        if count > 0 && (count >= max_sentences || total_words + words > max_words) {
            break;
        }
        chosen_start = Some(span.start);
        total_words += words;
        count += 1;
        if total_words > max_words {
            return take_last_words(slice, max_words);
        }
    }
    let start = chosen_start.unwrap_or(0);
    let end = spans.last().map_or(trimmed.len(), |span| span.end);
    trimmed[start..end].trim().to_owned()
}

/// Cap a following neighbour paragraph to at most `max_sentences` leading
/// sentences and `max_words` words.
pub fn cap_after_context(paragraph: &str, max_words: usize, max_sentences: usize) -> String {
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let max_words = max_words.max(1);
    let max_sentences = max_sentences.max(1);
    let spans = sentence_byte_spans(trimmed);
    if spans.is_empty() {
        return take_first_words(trimmed, max_words);
    }
    if spans.len() <= max_sentences && word_count(trimmed) <= max_words {
        return trimmed.to_owned();
    }

    let mut chosen_end = None;
    let mut total_words = 0usize;
    let mut count = 0usize;
    for span in &spans {
        let slice = trimmed[span.clone()].trim();
        let words = word_count(slice);
        if count > 0 && (count >= max_sentences || total_words + words > max_words) {
            break;
        }
        chosen_end = Some(span.end);
        total_words += words;
        count += 1;
        if total_words > max_words {
            return take_first_words(slice, max_words);
        }
    }
    let start = spans.first().map_or(0, |span| span.start);
    let end = chosen_end.unwrap_or(trimmed.len());
    trimmed[start..end].trim().to_owned()
}

/// Split the outer whitespace from the editable core of a whole text.
pub fn split_outer_whitespace(text: &str) -> (&str, &str, &str) {
    let trimmed_start = text.trim_start();
    if trimmed_start.is_empty() {
        return (text, "", "");
    }
    let leading = &text[..text.len() - trimmed_start.len()];
    let core = trimmed_start.trim_end();
    let trailing = &trimmed_start[core.len()..];
    (leading, core, trailing)
}

/// Group whole paragraphs into chunks of at most `target_words` where
/// possible. A single paragraph larger than the target stays whole.
pub fn chunk_for_experiment(text: &str, target_words: usize) -> ChunkedExperiment {
    let target = target_words.max(1);
    let parsed = parse_paragraphs(text);
    let paragraphs = &parsed.paragraphs;
    let mut chunks = Vec::new();
    let mut cursor_utf16 = parsed.leading.encode_utf16().count();
    let mut index = 0;
    while index < paragraphs.len() {
        let start = index;
        let mut words = word_count(&paragraphs[index].body);
        let mut end = index;
        while end + 1 < paragraphs.len() {
            let next_words = word_count(&paragraphs[end + 1].body);
            if words + next_words > target {
                break;
            }
            words += next_words;
            end += 1;
        }

        let mut chunk_text = String::new();
        for paragraph_index in start..=end {
            if paragraph_index > start {
                chunk_text.push_str(&paragraphs[paragraph_index - 1].separator_after);
            }
            chunk_text.push_str(&paragraphs[paragraph_index].body);
        }
        let separator_after = paragraphs[end].separator_after.clone();
        let text_utf16 = chunk_text.encode_utf16().count();
        let utf16_range = (cursor_utf16, cursor_utf16 + text_utf16);
        cursor_utf16 = utf16_range.1 + separator_after.encode_utf16().count();

        let before = (start > 0)
            .then(|| {
                cap_before_context(
                    &paragraphs[start - 1].body,
                    DEFAULT_CONTEXT_WORDS,
                    DEFAULT_CONTEXT_SENTENCES,
                )
            })
            .filter(|context| !context.is_empty());
        let after = (end + 1 < paragraphs.len())
            .then(|| {
                cap_after_context(
                    &paragraphs[end + 1].body,
                    DEFAULT_CONTEXT_WORDS,
                    DEFAULT_CONTEXT_SENTENCES,
                )
            })
            .filter(|context| !context.is_empty());

        chunks.push(ExperimentChunk {
            text: chunk_text,
            separator_after,
            before,
            after,
            utf16_range,
        });
        index = end + 1;
    }

    ChunkedExperiment {
        leading: parsed.leading,
        chunks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sentence(words: usize, tag: &str) -> String {
        let mut out = (0..words)
            .map(|index| format!("{tag}{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        out.push('.');
        out
    }

    #[test]
    fn parse_and_reconstitute_preserves_every_byte() {
        let text = "  One.\n\nTwo.\r\n\r\n\r\n  Three.\n";
        let parsed = parse_paragraphs(text);
        assert_eq!(parsed.leading, "  ");
        assert_eq!(parsed.paragraphs.len(), 3);
        let mut rebuilt = parsed.leading.clone();
        for paragraph in &parsed.paragraphs {
            rebuilt.push_str(&paragraph.body);
            rebuilt.push_str(&paragraph.separator_after);
        }
        assert_eq!(rebuilt, text);
    }

    #[test]
    fn chunks_group_whole_paragraphs_and_cap_neighbour_context() {
        let para_a = format!(
            "{} {} {} {}",
            sentence(30, "a1_"),
            sentence(30, "a2_"),
            sentence(30, "a3_"),
            sentence(30, "a4_")
        );
        let para_b = format!(
            "{} {} {} {} {}",
            sentence(40, "b1_"),
            sentence(40, "b2_"),
            sentence(40, "b3_"),
            sentence(40, "b4_"),
            sentence(40, "b5_")
        );
        let para_c = format!(
            "{} {} {} {} {}",
            sentence(40, "c1_"),
            sentence(40, "c2_"),
            sentence(40, "c3_"),
            sentence(40, "c4_"),
            sentence(40, "c5_")
        );
        let text = format!("{para_a}\n\n{para_b}\n\n{para_c}\n");
        let chunked = chunk_for_experiment(&text, 400);
        assert_eq!(chunked.chunks.len(), 2);
        // Chunk 0 holds para_a + para_b (320w); its after context is capped from para_c.
        let after = chunked.chunks[0].after.as_deref().unwrap();
        assert!(word_count(after) <= DEFAULT_CONTEXT_WORDS, "{after}");
        assert!(after.contains("c1_0") && after.contains("c3_0"));
        assert!(!after.contains("c4_0"));
        // Chunk 1 holds para_c; its before context is capped from the end of para_b.
        let before = chunked.chunks[1].before.as_deref().unwrap();
        assert!(word_count(before) <= DEFAULT_CONTEXT_WORDS, "{before}");
        assert!(before.contains("b5_0") && before.contains("b3_0"));
        assert!(!before.contains("b1_0"));

        let corrected: Vec<String> = chunked.chunks.iter().map(|c| c.text.clone()).collect();
        assert_eq!(chunked.reconstitute(&corrected), text);
    }

    #[test]
    fn single_giant_sentence_context_is_word_capped() {
        let giant = sentence(200, "w");
        let before = cap_before_context(&giant, 120, 3);
        let after = cap_after_context(&giant, 120, 3);
        assert_eq!(word_count(&before), 120);
        assert_eq!(word_count(&after), 120);
        assert!(before.ends_with("w199."));
        assert!(after.starts_with("w0 "));
    }

    #[test]
    fn chunk_ranges_are_utf16_ranges_in_the_original() {
        let text = "  😀 one\n\ntwo\n\nthree\n";
        let chunked = chunk_for_experiment(text, 1);
        assert_eq!(chunked.chunks.len(), 3);
        let units: Vec<u16> = text.encode_utf16().collect();
        for chunk in &chunked.chunks {
            let (start, end) = chunk.utf16_range;
            assert_eq!(String::from_utf16(&units[start..end]).unwrap(), chunk.text);
        }
    }

    #[test]
    fn outer_whitespace_split_roundtrips() {
        let text = " \nhello\nworld \n\n";
        let (leading, core, trailing) = split_outer_whitespace(text);
        assert_eq!(leading, " \n");
        assert_eq!(core, "hello\nworld");
        assert_eq!(trailing, " \n\n");
        assert_eq!(format!("{leading}{core}{trailing}"), text);
    }
}
