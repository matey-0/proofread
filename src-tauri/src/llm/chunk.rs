//! Split long proofreading input into ~400-word chunks at paragraph
//! boundaries, preserving every byte of original whitespace when rejoining,
//! exposing capped neighbouring paragraphs as read-only context, and caching
//! completed chunks in memory so local edits only re-query affected chunks.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use crate::analysis::stats::sentence_spans;

pub const TARGET_CHUNK_WORDS: usize = 400;
/// Leaner neighbour context cap (calibrated in Stage 12: cuts prefill words
/// 24–51% on multi-chunk documents while keeping quality parity and improving
/// boundary chunk cache hits).
pub const DEFAULT_CONTEXT_WORDS: usize = 80;
pub const DEFAULT_CONTEXT_SENTENCES: usize = 2;
const DEFAULT_CACHE_CAPACITY: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Text sent to the model for this chunk.
    pub text: String,
    /// Exact original whitespace after this chunk (before the next chunk, or
    /// trailing whitespace for the final chunk).
    pub separator_after: String,
    /// Capped trailing context from the preceding paragraph/unit, if any.
    pub before: Option<String>,
    /// Capped leading context from the following paragraph/unit, if any.
    pub after: Option<String>,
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

    /// Rejoin completed chunks `0..completed.len()` with their corrected text
    /// while leaving remaining chunks `completed.len()..` as their exact
    /// original text. Used for progressive chunk diffs and retaining completed
    /// chunks when Stop is pressed mid-run.
    pub fn join_completed_partial(&self, completed: &[String]) -> String {
        let mut out = String::new();
        out.push_str(&self.leading);
        for (index, chunk) in self.chunks.iter().enumerate() {
            match completed.get(index) {
                Some(text) => out.push_str(text),
                None => out.push_str(&chunk.text),
            }
            out.push_str(&chunk.separator_after);
        }
        out
    }

    /// Rejoin any subset of completed chunks (`Some(text)`) while leaving
    /// incomplete chunks (`None`) as their exact original text. Used for
    /// progressive concurrent chunk delivery and retaining completed chunks
    /// when Stop is pressed mid-run.
    pub fn join_completed_sparse(&self, completed: &[Option<String>]) -> String {
        let mut out = String::new();
        out.push_str(&self.leading);
        for (index, chunk) in self.chunks.iter().enumerate() {
            match completed.get(index).and_then(Option::as_deref) {
                Some(text) => out.push_str(text),
                None => out.push_str(&chunk.text),
            }
            out.push_str(&chunk.separator_after);
        }
        out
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

/// Exact structural cache key for a single chunk rewrite.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ChunkCacheKey {
    pub provider_id: String,
    pub base_url: String,
    pub model: String,
    pub context: String,
    pub ground_with_linters: bool,
    pub text: String,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Grounding diagnostics signature (empty when grounding is off).
    pub grounding_signature: String,
}

/// Bounded in-memory cache of completed chunk rewrites so editing one
/// paragraph in a long document only re-queries the affected chunk(s).
pub struct ChunkCache {
    capacity: usize,
    inner: Mutex<ChunkCacheInner>,
}

#[derive(Default)]
struct ChunkCacheInner {
    entries: HashMap<ChunkCacheKey, String>,
    order: VecDeque<ChunkCacheKey>,
}

impl Default for ChunkCache {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_CACHE_CAPACITY)
    }
}

impl ChunkCache {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            inner: Mutex::new(ChunkCacheInner::default()),
        }
    }

    pub fn get(&self, key: &ChunkCacheKey) -> Option<String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let value = guard.entries.get(key).cloned()?;
        if let Some(pos) = guard.order.iter().position(|existing| existing == key) {
            guard.order.remove(pos);
        }
        guard.order.push_back(key.clone());
        Some(value)
    }

    pub fn insert(&self, key: ChunkCacheKey, value: String) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(pos) = guard.order.iter().position(|existing| existing == &key) {
            guard.order.remove(pos);
        }
        guard.entries.insert(key.clone(), value);
        guard.order.push_back(key);
        while guard.entries.len() > self.capacity {
            let Some(oldest) = guard.order.pop_front() else {
                break;
            };
            guard.entries.remove(&oldest);
        }
    }

    pub fn clear(&self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.entries.clear();
        guard.order.clear();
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

/// Cap preceding read-only neighbour context to at most `max_sentences`
/// trailing sentences and `max_words` words.
pub fn cap_before_context(paragraph: &str, max_words: usize, max_sentences: usize) -> String {
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let max_words = max_words.max(1);
    let max_sentences = max_sentences.max(1);
    let spans = sentence_spans(trimmed);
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

/// Cap following read-only neighbour context to at most `max_sentences` leading
/// sentences and `max_words` words.
pub fn cap_after_context(paragraph: &str, max_words: usize, max_sentences: usize) -> String {
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let max_words = max_words.max(1);
    let max_sentences = max_sentences.max(1);
    let spans = sentence_spans(trimmed);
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

/// Split using the default ~400-word target.
pub fn split_text(text: &str) -> ChunkedText {
    split_text_with_target(text, TARGET_CHUNK_WORDS)
}

/// Split at paragraph boundaries into chunks of at most `target_words` words
/// where possible, attaching capped read-only context from the immediate
/// neighbouring units. A single oversized paragraph falls back to line,
/// sentence then word boundaries; a single oversized word remains one chunk.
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
        let start = index;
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
        let before = (start > 0)
            .then(|| {
                cap_before_context(
                    &atoms[start - 1].0,
                    DEFAULT_CONTEXT_WORDS,
                    DEFAULT_CONTEXT_SENTENCES,
                )
            })
            .filter(|context| !context.is_empty());
        let after = (end + 1 < atoms.len())
            .then(|| {
                cap_after_context(
                    &atoms[end + 1].0,
                    DEFAULT_CONTEXT_WORDS,
                    DEFAULT_CONTEXT_SENTENCES,
                )
            })
            .filter(|context| !context.is_empty());
        chunks.push(Chunk {
            text: chunk_text,
            separator_after: atoms[end].1.clone(),
            before,
            after,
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

    fn sentence(words: usize, tag: &str) -> String {
        let mut out = (0..words)
            .map(|index| format!("{tag}{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        out.push('.');
        out
    }

    #[test]
    fn short_text_is_one_chunk_and_keeps_leading_and_trailing_whitespace() {
        let text = "  Hello world.\n\nSecond paragraph.\n";
        let chunked = split_text(text);
        assert_eq!(chunked.leading, "  ");
        assert_eq!(chunked.chunks.len(), 1);
        assert_eq!(chunked.chunks[0].text, "Hello world.\n\nSecond paragraph.");
        assert_eq!(chunked.chunks[0].separator_after, "\n");
        assert_eq!(chunked.chunks[0].before, None);
        assert_eq!(chunked.chunks[0].after, None);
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
    fn long_text_splits_at_paragraph_boundaries_and_caps_neighbours() {
        let paragraphs = [
            format!(
                "{} {} {} {}",
                sentence(40, "a1_"),
                sentence(40, "a2_"),
                sentence(40, "a3_"),
                sentence(40, "a4_")
            ),
            format!(
                "{} {} {} {} {}",
                sentence(40, "b1_"),
                sentence(40, "b2_"),
                sentence(40, "b3_"),
                sentence(40, "b4_"),
                sentence(40, "b5_")
            ),
            format!(
                "{} {} {} {} {}",
                sentence(40, "c1_"),
                sentence(40, "c2_"),
                sentence(40, "c3_"),
                sentence(40, "c4_"),
                sentence(40, "c5_")
            ),
            paragraph(150, "d"),
        ];
        let separators = ["\r\n\r\n  ", "\n\n\n", "\n \n", "\r\n  "];
        let mut text = String::from("  \r\n");
        for (index, paragraph) in paragraphs.iter().enumerate() {
            text.push_str(paragraph);
            if let Some(separator) = separators.get(index) {
                text.push_str(separator);
            }
        }

        let chunked = split_text_with_target(&text, 400);
        assert_eq!(chunked.leading, "  \r\n");
        // 160 + 200 = 360 fits; 200 + 150 = 350 fits.
        assert_eq!(chunked.chunks.len(), 2);
        assert_eq!(chunked.chunks[0].separator_after, "\n\n\n");
        assert_eq!(chunked.chunks[1].separator_after, "\r\n  ");
        assert_eq!(chunked.chunks[0].before, None);
        let after = chunked.chunks[0].after.as_deref().unwrap();
        assert!(word_count(after) <= DEFAULT_CONTEXT_WORDS, "{after}");
        assert!(after.contains("c1_0") && after.contains("c2_0"));
        assert!(!after.contains("c3_0"));
        let before = chunked.chunks[1].before.as_deref().unwrap();
        assert!(word_count(before) <= DEFAULT_CONTEXT_WORDS, "{before}");
        assert!(before.contains("b5_0") && before.contains("b4_0"));
        assert!(!before.contains("b3_0"));
        assert_eq!(chunked.chunks[1].after, None);
        assert_eq!(reconstitute(&chunked), text);
    }

    #[test]
    fn join_completed_partial_keeps_remaining_chunks_exact() {
        let text = "  one\n\n\n  two\r\n\t \r\nthree\n";
        let chunked = split_text_with_target(text, 1);
        assert_eq!(
            chunked.join_completed_partial(&["ONE".to_owned()]),
            "  ONE\n\n\n  two\r\n\t \r\nthree\n"
        );
        assert_eq!(chunked.join_completed_partial(&[]), text);
        assert_eq!(
            chunked.join_completed_sparse(&[None, Some("TWO".to_owned()), None]),
            "  one\n\n\n  TWO\r\n\t \r\nthree\n"
        );
    }

    #[test]
    fn chunk_cache_hits_and_evicts_oldest() {
        let cache = ChunkCache::with_capacity(2);
        let key = |text: &str| ChunkCacheKey {
            provider_id: "p".to_owned(),
            base_url: "http://localhost:1".to_owned(),
            model: "m".to_owned(),
            context: String::new(),
            ground_with_linters: false,
            text: text.to_owned(),
            before: None,
            after: None,
            grounding_signature: String::new(),
        };
        cache.insert(key("a"), "A".to_owned());
        cache.insert(key("b"), "B".to_owned());
        // Touch "a" so "b" becomes oldest.
        assert_eq!(cache.get(&key("a")).as_deref(), Some("A"));
        cache.insert(key("c"), "C".to_owned());
        assert_eq!(cache.get(&key("b")), None);
        assert_eq!(cache.get(&key("a")).as_deref(), Some("A"));
        assert_eq!(cache.get(&key("c")).as_deref(), Some("C"));
        cache.clear();
        assert_eq!(cache.get(&key("a")), None);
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
        let sentence_text = "This sentence has seven words.";
        let body = std::iter::repeat_n(sentence_text, 100)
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
