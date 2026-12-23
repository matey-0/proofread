use std::collections::HashSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::readability::{
    clamp_wpm, complexity_score, flesch_kincaid_grade, flesch_reading_ease, readability_label,
    syllable_count,
};
use super::words::{lowercase_word, words};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Statistics {
    pub words: usize,
    pub unique_words: usize,
    pub characters: usize,
    pub characters_without_spaces: usize,
    pub sentences: usize,
    pub read_time_seconds: u32,
    pub reading_wpm: u32,
    pub average_words_per_sentence: f64,
    pub short_sentences: usize,
    pub medium_sentences: usize,
    pub long_sentences: usize,
    pub flesch_kincaid_grade: f64,
    pub flesch_reading_ease: f64,
    pub readability_label: String,
    pub complexity_score: u8,
    pub vocabulary_diversity_percent: f64,
    pub average_chars_per_word_with_spaces: f64,
    pub average_chars_per_word_without_spaces: f64,
    pub paragraphs: usize,
    pub words_per_paragraph: f64,
    pub sentences_per_paragraph: f64,
}

const ABBREVIATIONS: &[&str] = &[
    "mr.", "mrs.", "ms.", "miss.", "dr.", "prof.", "sr.", "jr.", "st.", "mt.", "vs.", "etc.",
    "e.g.", "i.e.", "fig.", "no.", "vol.", "a.m.", "p.m.", "u.s.", "u.k.", "u.n.",
];

fn trim_trailing_closers(segment: &str) -> &str {
    segment.trim_end_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '"' | '“' | '”' | '\'' | '’' | ')' | ']')
    })
}

fn last_token(segment: &str) -> String {
    trim_trailing_closers(segment)
        .rsplit(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '“' | '”' | '(' | '['))
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

fn ends_with_abbreviation(segment: &str) -> bool {
    let token = last_token(segment);
    if ABBREVIATIONS.contains(&token.as_str()) {
        return true;
    }
    // Initials such as "J. R. R." and dotted abbreviations such as "U.K.".
    token.ends_with('.')
        && token
            .trim_end_matches('.')
            .split('.')
            .all(|part| part.chars().count() == 1)
}

fn ends_with_ellipsis(segment: &str) -> bool {
    let trimmed = trim_trailing_closers(segment);
    trimmed.ends_with("...") || trimmed.ends_with('…')
}

fn ends_with_decimal_point(segment: &str) -> bool {
    let trimmed = trim_trailing_closers(segment);
    let mut chars = trimmed.chars().rev();
    matches!((chars.next(), chars.next()), (Some('.'), Some(ch)) if ch.is_ascii_digit())
}

fn starts_with_digit(segment: &str) -> bool {
    segment
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '“' | '('))
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
}

fn apply_quotes(mut open: i32, segment: &str) -> i32 {
    for ch in segment.chars() {
        match ch {
            '"' => open = if open == 0 { 1 } else { open - 1 },
            '“' => open += 1,
            '”' if open > 0 => open -= 1,
            _ => {}
        }
    }
    open
}

fn should_merge(previous: &str, next: &str, quote_balance: i32) -> bool {
    if previous.trim().is_empty() || next.trim().is_empty() {
        return false;
    }
    if ends_with_ellipsis(previous) {
        return true;
    }
    if ends_with_abbreviation(previous) {
        return true;
    }
    if ends_with_decimal_point(previous) && starts_with_digit(next) {
        return true;
    }
    quote_balance != 0
}

/// Split text into sentence byte ranges using unicode-segmentation's UAX #29
/// sentence boundaries, then merge boundary exceptions (abbreviations, decimals,
/// ellipses and open quoted speech).
pub(crate) fn sentence_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut open_quotes = 0i32;
    let mut offset = 0;

    for segment in text.split_sentence_bounds() {
        let segment_start = offset;
        let segment_end = segment_start + segment.len();
        offset = segment_end;
        if segment.trim().is_empty() {
            continue;
        }
        let trimmed_start = segment_start + segment.len() - segment.trim_start().len();
        let trimmed_end = segment_start + segment.trim_end().len();
        let next = &text[trimmed_start..trimmed_end];
        if let Some(last) = spans.last_mut() {
            let previous = &text[last.start..last.end];
            if should_merge(previous, next, open_quotes) {
                let merged_start = last.start;
                *last = merged_start..trimmed_end;
                open_quotes = apply_quotes(open_quotes, next);
                continue;
            }
        }
        open_quotes = apply_quotes(0, next);
        spans.push(trimmed_start..trimmed_end);
    }
    spans
}

/// Split text into sentences using unicode-segmentation's UAX #29 sentence
/// boundaries, then merge boundary exceptions (abbreviations, decimals,
/// ellipses and open quoted speech).
pub fn split_sentences(text: &str) -> Vec<String> {
    sentence_spans(text)
        .into_iter()
        .map(|range| text[range].trim().to_owned())
        .filter(|sentence| sentence.chars().any(char::is_alphanumeric))
        .collect()
}

/// Split paragraphs on blank lines (or non-empty lines separated by blank
/// space), trimming surrounding whitespace.
pub fn split_paragraphs(text: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut current = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join("\n").trim().to_owned());
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join("\n").trim().to_owned());
    }
    paragraphs.retain(|paragraph| !paragraph.trim().is_empty());
    paragraphs
}

fn reading_time_seconds(word_count: usize, wpm: u32) -> u32 {
    if word_count == 0 {
        return 0;
    }
    let wpm = wpm.max(1) as f64;
    ((word_count as f64 / wpm) * 60.0).round().max(1.0) as u32
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

pub fn statistics(text: &str, wpm: Option<u32>) -> Statistics {
    let wpm = clamp_wpm(wpm);
    let word_tokens = words(text);
    let word_count = word_tokens.len();
    let characters = text.chars().count();
    let characters_without_spaces = text.chars().filter(|ch| !ch.is_whitespace()).count();

    let sentences = split_sentences(text);
    let sentence_count = sentences.len();
    let mut short_sentences = 0usize;
    let mut medium_sentences = 0usize;
    let mut long_sentences = 0usize;
    for sentence in &sentences {
        let length = words(sentence).len();
        if length <= 10 {
            short_sentences += 1;
        } else if length <= 20 {
            medium_sentences += 1;
        } else {
            long_sentences += 1;
        }
    }

    let unique_words = word_tokens
        .iter()
        .map(|word| lowercase_word(word.text))
        .collect::<HashSet<_>>()
        .len();

    let syllables: usize = word_tokens
        .iter()
        .map(|word| syllable_count(word.text))
        .sum();
    let rare_words = word_tokens
        .iter()
        .filter(|word| syllable_count(word.text) >= 3)
        .count();

    let average_words_per_sentence = if sentence_count == 0 {
        0.0
    } else {
        round1(word_count as f64 / sentence_count as f64)
    };
    let syllables_per_word = if word_count == 0 {
        0.0
    } else {
        syllables as f64 / word_count as f64
    };
    let rare_word_ratio = if word_count == 0 {
        0.0
    } else {
        rare_words as f64 / word_count as f64
    };
    let raw_grade = flesch_kincaid_grade(word_count, sentence_count, syllables);
    let grade_value = round1(raw_grade);
    let ease_value = round1(flesch_reading_ease(word_count, sentence_count, syllables));

    let paragraphs = split_paragraphs(text);
    let paragraph_count = paragraphs.len();
    let paragraph_sentences: usize = paragraphs
        .iter()
        .map(|paragraph| split_sentences(paragraph).len())
        .sum();
    let words_per_paragraph = if paragraph_count == 0 {
        0.0
    } else {
        round1(word_count as f64 / paragraph_count as f64)
    };
    let sentences_per_paragraph = if paragraph_count == 0 {
        0.0
    } else {
        round1(paragraph_sentences as f64 / paragraph_count as f64)
    };

    Statistics {
        words: word_count,
        unique_words,
        characters,
        characters_without_spaces,
        sentences: sentence_count,
        read_time_seconds: reading_time_seconds(word_count, wpm),
        reading_wpm: wpm,
        average_words_per_sentence,
        short_sentences,
        medium_sentences,
        long_sentences,
        flesch_kincaid_grade: grade_value,
        flesch_reading_ease: ease_value,
        readability_label: readability_label(raw_grade).to_owned(),
        complexity_score: complexity_score(
            if sentence_count == 0 {
                0.0
            } else {
                word_count as f64 / sentence_count as f64
            },
            syllables_per_word,
            rare_word_ratio,
        ),
        vocabulary_diversity_percent: if word_count == 0 {
            0.0
        } else {
            round1(unique_words as f64 / word_count as f64 * 100.0)
        },
        average_chars_per_word_with_spaces: if word_count == 0 {
            0.0
        } else {
            round2(characters as f64 / word_count as f64)
        },
        average_chars_per_word_without_spaces: if word_count == 0 {
            0.0
        } else {
            round2(characters_without_spaces as f64 / word_count as f64)
        },
        paragraphs: paragraph_count,
        words_per_paragraph,
        sentences_per_paragraph,
    }
}

/// Default 238 wpm reading-time helper.
pub fn read_time_seconds(words: usize, wpm: Option<u32>) -> u32 {
    reading_time_seconds(words, clamp_wpm(wpm))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::readability::DEFAULT_WPM;

    #[test]
    fn empty_text_statistics_are_zeroed() {
        let stats = statistics("", None);
        assert_eq!(stats.words, 0);
        assert_eq!(stats.characters, 0);
        assert_eq!(stats.sentences, 0);
        assert_eq!(stats.read_time_seconds, 0);
        assert_eq!(stats.paragraphs, 0);
        assert_eq!(stats.reading_wpm, DEFAULT_WPM);
        assert_eq!(stats.short_sentences, 0);
    }

    #[test]
    fn counts_words_characters_and_paragraphs() {
        let text = "One two three.\nStill the first paragraph.\n\nSecond paragraph here.";
        let stats = statistics(text, Some(200));
        assert_eq!(stats.words, 10);
        assert_eq!(stats.characters, text.chars().count());
        assert_eq!(
            stats.characters_without_spaces,
            text.chars().filter(|ch| !ch.is_whitespace()).count()
        );
        assert_eq!(stats.paragraphs, 2);
        assert_eq!(stats.sentences, 3);
        assert_eq!(stats.read_time_seconds, 3);
        assert_eq!(stats.reading_wpm, 200);
    }

    #[test]
    fn histogram_uses_short_medium_long_buckets() {
        let text = "One two three four five six seven eight nine ten. \
                    One two three four five six seven eight nine ten eleven twelve. \
                    One two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twentyone.";
        let stats = statistics(text, None);
        assert_eq!(stats.sentences, 3);
        assert_eq!(stats.short_sentences, 1);
        assert_eq!(stats.medium_sentences, 1);
        assert_eq!(stats.long_sentences, 1);
        assert_eq!(stats.average_words_per_sentence, 14.3);
    }

    #[test]
    fn vocabulary_diversity_and_average_characters() {
        let stats = statistics("cat cat dog.", None);
        assert_eq!(stats.words, 3);
        assert_eq!(stats.unique_words, 2);
        assert_eq!(stats.vocabulary_diversity_percent, 66.7);
        assert_eq!(stats.average_chars_per_word_without_spaces, 3.33);
        assert_eq!(stats.average_chars_per_word_with_spaces, 4.0);
    }

    #[test]
    fn fixture_paragraph_statistics_match_implementation() {
        // Paragraph from the Kagi screenshot fixture (samples/sample3.out.txt).
        // Section 16's target numbers (about 191 words / 7 sentences / 3 long
        // sentences) do not match this paragraph; keep the computed values
        // pinned here rather than changing the documented targets or samples.
        let fixture = include_str!("../../../samples/sample3.out.txt");
        let paragraph = fixture.lines().next().unwrap_or_default();
        let stats = statistics(paragraph, None);
        assert_eq!(stats.words, 245);
        assert_eq!(stats.unique_words, 133);
        assert_eq!(stats.characters, 1359);
        assert_eq!(stats.characters_without_spaces, 1120);
        assert_eq!(stats.sentences, 9);
        assert_eq!(stats.read_time_seconds, 62);
        assert_eq!(stats.average_words_per_sentence, 27.2);
        assert_eq!(stats.short_sentences, 2);
        assert_eq!(stats.medium_sentences, 2);
        assert_eq!(stats.long_sentences, 5);
        assert_eq!(stats.flesch_kincaid_grade, 12.8);
        assert_eq!(stats.flesch_reading_ease, 52.1);
        assert_eq!(stats.readability_label, "High school");
        assert_eq!(stats.complexity_score, 69);
        assert_eq!(stats.vocabulary_diversity_percent, 54.3);
        assert_eq!(stats.average_chars_per_word_with_spaces, 5.55);
        assert_eq!(stats.average_chars_per_word_without_spaces, 4.57);
        assert_eq!(stats.paragraphs, 1);
        assert_eq!(stats.words_per_paragraph, 245.0);
        assert_eq!(stats.sentences_per_paragraph, 9.0);
    }

    #[test]
    fn sentence_split_handles_abbreviations_ellipsis_decimals_and_quotes() {
        assert_eq!(split_sentences("Mr. Smith went home. He slept.").len(), 2);
        assert_eq!(split_sentences("Use e.g. this one. Then stop.").len(), 2);
        assert_eq!(split_sentences("It costs 3.14 dollars. Nice.").len(), 2);
        assert_eq!(split_sentences("Wait... What happened?").len(), 1);
        assert_eq!(split_sentences("\"Hello there.\" Then she left.").len(), 2);
        assert_eq!(
            split_sentences("He said, \"Stop. Wait for me.\" Then left.").len(),
            2
        );
    }
}
