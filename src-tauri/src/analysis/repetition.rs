use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::offsets::{byte_to_utf16, utf16_to_byte};

use super::stats::sentence_spans;
use super::words::{lowercase_word, words, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum RepetitionSeverity {
    Low,
    Medium,
    High,
}

impl RepetitionSeverity {
    fn reviewable(self) -> bool {
        matches!(self, Self::Medium | Self::High)
    }

    fn downgrade(self) -> Self {
        match self {
            Self::High => Self::Medium,
            Self::Medium | Self::Low => Self::Low,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum RepetitionVerdict {
    Intentional,
    Distracting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Occurrence {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepeatedWord {
    pub word: String,
    pub count: usize,
    pub occurrences: Vec<Occurrence>,
    pub severity: RepetitionSeverity,
    #[serde(default)]
    pub verdict: Option<RepetitionVerdict>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepeatedPhrase {
    pub phrase: String,
    pub count: usize,
    pub occurrences: Vec<Occurrence>,
    pub severity: RepetitionSeverity,
    #[serde(default)]
    pub verdict: Option<RepetitionVerdict>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepetitionResult {
    pub words: Vec<RepeatedWord>,
    pub phrases: Vec<RepeatedPhrase>,
}

/// One repeated item sent to the LLM review pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepetitionReviewItem {
    pub id: String,
    /// `word` or `phrase`.
    pub kind: String,
    pub term: String,
    pub count: usize,
    pub severity: RepetitionSeverity,
    pub sentences: Vec<String>,
}

/// A parsed verdict for one repeated item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepetitionReviewVerdict {
    pub id: String,
    pub verdict: RepetitionVerdict,
    pub reason: String,
}

const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "actually",
    "after",
    "again",
    "against",
    "ain't",
    "all",
    "am",
    "an",
    "and",
    "any",
    "anybody",
    "anyone",
    "anything",
    "are",
    "aren't",
    "as",
    "at",
    "basically",
    "be",
    "because",
    "been",
    "before",
    "being",
    "below",
    "between",
    "both",
    "but",
    "by",
    "can",
    "can't",
    "cannot",
    "could",
    "could've",
    "couldn't",
    "daren't",
    "did",
    "didn't",
    "do",
    "does",
    "doesn't",
    "doing",
    "don't",
    "down",
    "during",
    "each",
    "everybody",
    "everyone",
    "everything",
    "few",
    "for",
    "from",
    "further",
    "gonna",
    "gotta",
    "had",
    "hadn't",
    "has",
    "hasn't",
    "have",
    "haven't",
    "having",
    "he",
    "he'd",
    "he'll",
    "he's",
    "her",
    "here",
    "here's",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "how'd",
    "how'll",
    "how's",
    "i",
    "i'd",
    "i'll",
    "i'm",
    "i've",
    "if",
    "in",
    "into",
    "is",
    "isn't",
    "it",
    "it'd",
    "it'll",
    "it's",
    "its",
    "itself",
    "just",
    "let's",
    "literally",
    "ma'am",
    "maybe",
    "me",
    "might've",
    "mightn't",
    "more",
    "most",
    "must've",
    "mustn't",
    "my",
    "myself",
    "needn't",
    "no",
    "nobody",
    "nor",
    "not",
    "nothing",
    "now",
    "o'clock",
    "of",
    "off",
    "on",
    "once",
    "only",
    "or",
    "other",
    "our",
    "ours",
    "ourselves",
    "out",
    "over",
    "own",
    "perhaps",
    "quite",
    "rather",
    "really",
    "same",
    "shan't",
    "she",
    "she'd",
    "she'll",
    "she's",
    "should",
    "should've",
    "shouldn't",
    "so",
    "some",
    "somebody",
    "someone",
    "something",
    "such",
    "than",
    "that",
    "that'd",
    "that'll",
    "that's",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "there'd",
    "there'll",
    "there's",
    "these",
    "they",
    "they'd",
    "they'll",
    "they're",
    "they've",
    "thing",
    "things",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "very",
    "vs",
    "wanna",
    "was",
    "wasn't",
    "we",
    "we'd",
    "we'll",
    "we're",
    "we've",
    "were",
    "weren't",
    "what",
    "what'd",
    "what'll",
    "what're",
    "what's",
    "what've",
    "when",
    "where",
    "where'd",
    "where'll",
    "where's",
    "which",
    "while",
    "who",
    "who'd",
    "who'll",
    "who're",
    "who's",
    "who've",
    "whom",
    "why",
    "why'd",
    "why's",
    "will",
    "with",
    "won't",
    "would",
    "would've",
    "wouldn't",
    "y'all",
    "you",
    "you'd",
    "you'll",
    "you're",
    "you've",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

fn is_stopword(word: &str) -> bool {
    STOPWORDS.binary_search(&word).is_ok()
}

/// Repetition severity thresholds in one place. A word or phrase is only
/// Medium/High when both its raw count and its rate per 100 words reach the
/// threshold, so a few uses in a long text stay Low. Proper names and titles
/// are always Low regardless of count or rate.
struct SeverityThresholds {
    min_count: usize,
    medium_count: usize,
    medium_rate_per_100: f64,
    high_count: usize,
    high_rate_per_100: f64,
}

const SEVERITY_THRESHOLDS: SeverityThresholds = SeverityThresholds {
    min_count: 3,
    medium_count: 5,
    medium_rate_per_100: 1.0,
    high_count: 8,
    high_rate_per_100: 2.0,
};

const GENERAL_PHRASE_MIN_WORDS: usize = 3;
const PHRASE_MAX_WORDS: usize = 6;

/// Very small suffix stripper used only for grouping repeated words.
pub(crate) fn lemma_lite(word: &str) -> String {
    let mut lemma = word.to_owned();
    for suffix in [
        "ingly", "edly", "ation", "ities", "ies", "ing", "ed", "es", "s",
    ] {
        if lemma.len() > suffix.len() + 3 && lemma.ends_with(suffix) {
            lemma.truncate(lemma.len() - suffix.len());
            if suffix == "ies" {
                lemma.push('y');
            }
            break;
        }
    }
    lemma
}

fn severity_for(count: usize, total_words: usize, proper: bool) -> RepetitionSeverity {
    if proper || total_words == 0 {
        return RepetitionSeverity::Low;
    }
    let rate_per_100 = count as f64 * 100.0 / total_words as f64;
    if count >= SEVERITY_THRESHOLDS.high_count
        && rate_per_100 >= SEVERITY_THRESHOLDS.high_rate_per_100
    {
        RepetitionSeverity::High
    } else if count >= SEVERITY_THRESHOLDS.medium_count
        && rate_per_100 >= SEVERITY_THRESHOLDS.medium_rate_per_100
    {
        RepetitionSeverity::Medium
    } else {
        RepetitionSeverity::Low
    }
}

fn starts_uppercase(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_uppercase)
}

fn occurrence(text: &str, start: usize, end: usize) -> Occurrence {
    Occurrence {
        start: byte_to_utf16(text, start),
        end: byte_to_utf16(text, end),
    }
}

/// Mark the first word of each sentence so sentence-start capitalisation can be
/// ignored when detecting proper names.
fn sentence_start_flags(text: &str, words: &[Word<'_>]) -> Vec<bool> {
    let mut flags = vec![false; words.len()];
    let mut word_index = 0;
    for span in sentence_spans(text) {
        while word_index < words.len() && words[word_index].start < span.start {
            word_index += 1;
        }
        if word_index < words.len() && words[word_index].start < span.end {
            flags[word_index] = true;
            word_index += 1;
        }
        while word_index < words.len() && words[word_index].start < span.end {
            word_index += 1;
        }
    }
    flags
}

struct CapitalizationState {
    has_away_non_stopword: bool,
    all_away_capitalized: bool,
}

/// Only non-stopword tokens away from sentence starts count as evidence of a
/// proper name. Every such token must start uppercase for consistent
/// capitalisation.
fn capitalization_state(
    start: usize,
    length: usize,
    words: &[Word<'_>],
    lowercase: &[String],
    sentence_starts: &[bool],
) -> CapitalizationState {
    let mut state = CapitalizationState {
        has_away_non_stopword: false,
        all_away_capitalized: true,
    };
    for index in start..start + length {
        if sentence_starts[index] || is_stopword(&lowercase[index]) {
            continue;
        }
        if !words[index].text.chars().any(char::is_alphabetic) {
            continue;
        }
        state.has_away_non_stopword = true;
        if !starts_uppercase(words[index].text) {
            state.all_away_capitalized = false;
        }
    }
    state
}

fn within_sentence(start: usize, length: usize, sentence_starts: &[bool]) -> bool {
    (start + 1..start + length).all(|index| !sentence_starts[index])
}

fn find_sequence(lowercase: &[String], needle: &[String]) -> Vec<usize> {
    if needle.is_empty() || lowercase.len() < needle.len() {
        return Vec::new();
    }
    (0..=lowercase.len() - needle.len())
        .filter(|&start| {
            lowercase[start..start + needle.len()]
                .iter()
                .zip(needle)
                .all(|(word, expected)| word == expected)
        })
        .collect()
}

fn repeated_words_with(
    text: &str,
    words: &[Word<'_>],
    sentence_starts: &[bool],
) -> Vec<RepeatedWord> {
    let total_words = words.len();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, word) in words.iter().enumerate() {
        let lowercase = lowercase_word(word.text);
        if is_stopword(&lowercase) {
            continue;
        }
        groups
            .entry(lemma_lite(&lowercase))
            .or_default()
            .push(index);
    }

    let mut result: Vec<_> = groups
        .into_iter()
        .filter(|(_, indexes)| indexes.len() >= SEVERITY_THRESHOLDS.min_count)
        .map(|(_lemma, indexes)| {
            let away: Vec<usize> = indexes
                .iter()
                .copied()
                .filter(|&index| !sentence_starts[index])
                .collect();
            let proper = !away.is_empty()
                && away
                    .iter()
                    .all(|&index| starts_uppercase(words[index].text));
            let word = lowercase_word(words[indexes[0]].text);
            let occurrences = indexes
                .iter()
                .map(|&index| {
                    let word = &words[index];
                    occurrence(text, word.start, word.end)
                })
                .collect();
            RepeatedWord {
                word,
                count: indexes.len(),
                occurrences,
                severity: severity_for(indexes.len(), total_words, proper),
                verdict: None,
                reason: None,
            }
        })
        .collect();
    result.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
    result
}

pub fn repeated_words(text: &str) -> Vec<RepeatedWord> {
    let tokens = words(text);
    let sentence_starts = sentence_start_flags(text, &tokens);
    repeated_words_with(text, &tokens, &sentence_starts)
}

struct PhraseCandidate {
    key: Vec<String>,
    indexes: Vec<usize>,
}

pub fn repeated_phrases(text: &str) -> Vec<RepeatedPhrase> {
    let tokens = words(text);
    let total_words = tokens.len();
    if total_words < 2 {
        return Vec::new();
    }
    let lowercase: Vec<String> = tokens
        .iter()
        .map(|word| lowercase_word(word.text))
        .collect();
    let sentence_starts = sentence_start_flags(text, &tokens);
    let repeated_word_lemmas: HashSet<String> = repeated_words_with(text, &tokens, &sentence_starts)
        .into_iter()
        .filter(|item| item.count >= SEVERITY_THRESHOLDS.min_count)
        .map(|item| lemma_lite(&item.word))
        .collect();

    // Detect proper names/titles of 2-6 words from consistent capitalisation
    // away from sentence starts. Once a leading "The" is stripped, re-scan the
    // whole text so "The Gadfly" and "Gadfly" merge into one canonical name.
    let mut proper_keys: HashSet<Vec<String>> = HashSet::new();
    for length in 2..=PHRASE_MAX_WORDS.min(total_words) {
        for start in 0..=total_words - length {
            if !within_sentence(start, length, &sentence_starts) {
                continue;
            }
            let state = capitalization_state(
                start,
                length,
                &tokens,
                &lowercase,
                &sentence_starts,
            );
            if !state.has_away_non_stopword || !state.all_away_capitalized {
                continue;
            }
            let mut key = lowercase[start..start + length].to_vec();
            if key.len() > 1 && key[0] == "the" {
                key.remove(0);
            }
            if !key.is_empty() {
                proper_keys.insert(key);
            }
        }
    }

    let mut proper_candidates = Vec::new();
    for key in proper_keys {
        let indexes: Vec<usize> = find_sequence(&lowercase, &key)
            .into_iter()
            .filter(|&start| within_sentence(start, key.len(), &sentence_starts))
            .collect();
        if indexes.len() < 2 {
            continue;
        }
        let mut has_away = false;
        let mut all_capitalized = true;
        for &start in &indexes {
            let state =
                capitalization_state(start, key.len(), &tokens, &lowercase, &sentence_starts);
            has_away |= state.has_away_non_stopword;
            all_capitalized &= state.all_away_capitalized;
        }
        if !has_away || !all_capitalized {
            continue;
        }
        if key.len() == 1 && repeated_word_lemmas.contains(&lemma_lite(&key[0])) {
            continue;
        }
        proper_candidates.push(PhraseCandidate { key, indexes });
    }

    let selected_proper_keys: HashSet<Vec<String>> = proper_candidates
        .iter()
        .map(|candidate| candidate.key.clone())
        .collect();

    let mut groups: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for length in GENERAL_PHRASE_MIN_WORDS..=PHRASE_MAX_WORDS.min(total_words) {
        for start in 0..=total_words - length {
            if !within_sentence(start, length, &sentence_starts) {
                continue;
            }
            groups
                .entry(lowercase[start..start + length].to_vec())
                .or_default()
                .push(start);
        }
    }

    let is_proper_duplicate = |key: &Vec<String>| -> bool {
        if selected_proper_keys.contains(key) {
            return true;
        }
        key.len() > 1
            && key[0] == "the"
            && selected_proper_keys.contains(&key[1..].to_vec())
    };

    let general_candidates: Vec<PhraseCandidate> = groups
        .into_iter()
        .filter(|(key, indexes)| indexes.len() >= 2 && !is_proper_duplicate(key))
        .map(|(key, indexes)| PhraseCandidate { key, indexes })
        .collect();

    let mut phrases = Vec::new();

    // General repeated phrases: longest match wins and claims its words.
    let mut general_candidates = general_candidates;
    general_candidates.sort_by(|a, b| {
        b.key
            .len()
            .cmp(&a.key.len())
            .then_with(|| b.indexes.len().cmp(&a.indexes.len()))
            .then_with(|| a.key.cmp(&b.key))
    });
    let mut claimed = vec![false; total_words];
    for candidate in general_candidates {
        let length = candidate.key.len();
        if candidate
            .indexes
            .iter()
            .any(|&index| claimed[index..index + length].iter().any(|claimed| *claimed))
        {
            continue;
        }
        for &index in &candidate.indexes {
            claimed[index..index + length].fill(true);
        }
        let occurrences = candidate
            .indexes
            .iter()
            .map(|&index| {
                occurrence(
                    text,
                    tokens[index].start,
                    tokens[index + length - 1].end,
                )
            })
            .collect();
        phrases.push(RepeatedPhrase {
            phrase: candidate.key.join(" "),
            count: candidate.indexes.len(),
            occurrences,
            severity: severity_for(candidate.indexes.len(), total_words, false),
            verdict: None,
            reason: None,
        });
    }

    // Proper names/titles: longest name wins, and severity is always Low.
    let mut proper_candidates = proper_candidates;
    proper_candidates.sort_by(|a, b| {
        b.key
            .len()
            .cmp(&a.key.len())
            .then_with(|| b.indexes.len().cmp(&a.indexes.len()))
            .then_with(|| a.key.cmp(&b.key))
    });
    let mut claimed_proper = vec![false; total_words];
    for candidate in proper_candidates {
        let length = candidate.key.len();
        if candidate
            .indexes
            .iter()
            .any(|&index| {
                claimed_proper[index..index + length]
                    .iter()
                    .any(|claimed| *claimed)
            })
        {
            continue;
        }
        for &index in &candidate.indexes {
            claimed_proper[index..index + length].fill(true);
        }
        let occurrences = candidate
            .indexes
            .iter()
            .map(|&index| {
                occurrence(
                    text,
                    tokens[index].start,
                    tokens[index + length - 1].end,
                )
            })
            .collect();
        phrases.push(RepeatedPhrase {
            phrase: candidate.key.join(" "),
            count: candidate.indexes.len(),
            occurrences,
            severity: RepetitionSeverity::Low,
            verdict: None,
            reason: None,
        });
    }

    phrases.sort_by(|a, b| {
        b.phrase
            .split_whitespace()
            .count()
            .cmp(&a.phrase.split_whitespace().count())
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.phrase.cmp(&b.phrase))
    });
    phrases
}

fn sentences_for_occurrences(text: &str, occurrences: &[Occurrence]) -> Vec<String> {
    let spans = sentence_spans(text);
    let mut seen = HashSet::new();
    let mut sentences = Vec::new();
    for item in occurrences {
        let start = utf16_to_byte(text, item.start);
        let end = utf16_to_byte(text, item.end);
        let span = spans
            .iter()
            .find(|span| span.start <= start && start < span.end)
            .or_else(|| {
                spans
                    .iter()
                    .find(|span| span.start < end && span.end > start)
            });
        let Some(span) = span else {
            continue;
        };
        let sentence = text[span.clone()]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !sentence.is_empty() && seen.insert(sentence.clone()) {
            sentences.push(sentence);
        }
    }
    sentences
}

/// Build one review item for every Medium/High word or phrase, with the
/// sentences each appears in. Low items (including proper names) are never
/// sent to the model.
pub fn review_prompt_items(text: &str, result: &RepetitionResult) -> Vec<RepetitionReviewItem> {
    let mut items = Vec::new();
    for word in &result.words {
        if !word.severity.reviewable() {
            continue;
        }
        items.push(RepetitionReviewItem {
            id: format!("word:{}", word.word),
            kind: "word".to_owned(),
            term: word.word.clone(),
            count: word.count,
            severity: word.severity,
            sentences: sentences_for_occurrences(text, &word.occurrences),
        });
    }
    for phrase in &result.phrases {
        if !phrase.severity.reviewable() {
            continue;
        }
        items.push(RepetitionReviewItem {
            id: format!("phrase:{}", phrase.phrase),
            kind: "phrase".to_owned(),
            term: phrase.phrase.clone(),
            count: phrase.count,
            severity: phrase.severity,
            sentences: sentences_for_occurrences(text, &phrase.occurrences),
        });
    }
    items
}

/// Apply strict LLM verdicts to the local result. Every Medium/High item must
/// have exactly one verdict; intentional items drop one severity level,
/// distracting items keep their level. Reasons are attached to both. Nothing
/// is hidden.
pub fn apply_review(
    mut result: RepetitionResult,
    verdicts: &[RepetitionReviewVerdict],
) -> Result<RepetitionResult, String> {
    let mut by_id: HashMap<&str, &RepetitionReviewVerdict> = HashMap::new();
    for verdict in verdicts {
        if by_id.insert(verdict.id.as_str(), verdict).is_some() {
            return Err(format!(
                "the repetition review contains duplicate id “{}”",
                verdict.id
            ));
        }
    }

    let mut expected = HashSet::new();
    for word in &result.words {
        if word.severity.reviewable() {
            expected.insert(format!("word:{}", word.word));
        }
    }
    for phrase in &result.phrases {
        if phrase.severity.reviewable() {
            expected.insert(format!("phrase:{}", phrase.phrase));
        }
    }

    for verdict in verdicts {
        if !expected.contains(&verdict.id) {
            return Err(format!(
                "the repetition review returned an unknown id “{}”",
                verdict.id
            ));
        }
    }

    for word in &mut result.words {
        if !word.severity.reviewable() {
            continue;
        }
        let id = format!("word:{}", word.word);
        let review = by_id
            .get(id.as_str())
            .ok_or_else(|| format!("the repetition review is missing a verdict for “{id}”"))?;
        word.verdict = Some(review.verdict);
        word.reason = Some(review.reason.clone());
        if review.verdict == RepetitionVerdict::Intentional {
            word.severity = word.severity.downgrade();
        }
    }
    for phrase in &mut result.phrases {
        if !phrase.severity.reviewable() {
            continue;
        }
        let id = format!("phrase:{}", phrase.phrase);
        let review = by_id
            .get(id.as_str())
            .ok_or_else(|| format!("the repetition review is missing a verdict for “{id}”"))?;
        phrase.verdict = Some(review.verdict);
        phrase.reason = Some(review.reason.clone());
        if review.verdict == RepetitionVerdict::Intentional {
            phrase.severity = phrase.severity.downgrade();
        }
    }
    Ok(result)
}

pub fn analyze(text: &str) -> RepetitionResult {
    RepetitionResult {
        words: repeated_words(text),
        phrases: repeated_phrases(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long_text_with(repeated: &str, count: usize, total_words: usize) -> String {
        let mut parts: Vec<String> = vec![repeated.to_owned(); count];
        for index in 0..total_words.saturating_sub(count) {
            parts.push(format!("filler{index}"));
        }
        parts.join(" ")
    }

    #[test]
    fn repeated_words_ignore_stopwords_and_return_utf16_offsets() {
        let text = "Cat cat CAT. The cat sat; cats cat. 😀 cat";
        let result = repeated_words(text);
        let cat = result.iter().find(|item| item.word == "cat").unwrap();
        assert_eq!(cat.count, 6);
        assert!(!result.iter().any(|item| item.word == "the"));
        assert!(cat.occurrences.iter().all(|item| item.end > item.start));
    }

    #[test]
    fn repeated_words_use_utf16_offsets_after_emoji() {
        let text = "😀 cat cat cat";
        let result = repeated_words(text);
        let cat = result.iter().find(|item| item.word == "cat").unwrap();
        assert_eq!(cat.occurrences[0], Occurrence { start: 3, end: 6 });
    }

    #[test]
    fn repeated_words_three_or_four_uses_are_low_severity() {
        for text in [
            "cat cat cat",
            "cat cat cat cat",
            "cat cat cat dog dog dog dog",
        ] {
            let result = repeated_words(text);
            let cat = result.iter().find(|item| item.word == "cat").unwrap();
            assert_eq!(cat.severity, RepetitionSeverity::Low, "{text}");
        }

        let five_result = repeated_words("cat cat cat cat cat dog");
        let five = five_result
            .iter()
            .find(|item| item.word == "cat")
            .unwrap();
        assert_eq!(five.count, 5);
        assert_eq!(five.severity, RepetitionSeverity::Medium);

        let eight_result = repeated_words(&"cat ".repeat(8));
        let eight = eight_result.iter().find(|item| item.word == "cat").unwrap();
        assert_eq!(eight.count, 8);
        assert_eq!(eight.severity, RepetitionSeverity::High);
    }

    #[test]
    fn severity_scales_with_occurrences_per_hundred_words() {
        let sparse_medium = long_text_with("cat", 5, 1000);
        let cat = repeated_words(&sparse_medium)
            .into_iter()
            .find(|item| item.word == "cat")
            .unwrap();
        assert_eq!(cat.count, 5);
        assert_eq!(cat.severity, RepetitionSeverity::Low);

        let medium = long_text_with("cat", 8, 500);
        let cat = repeated_words(&medium)
            .into_iter()
            .find(|item| item.word == "cat")
            .unwrap();
        assert_eq!(cat.severity, RepetitionSeverity::Medium);

        let high = long_text_with("cat", 8, 300);
        let cat = repeated_words(&high)
            .into_iter()
            .find(|item| item.word == "cat")
            .unwrap();
        assert_eq!(cat.severity, RepetitionSeverity::High);
    }

    #[test]
    fn contractions_and_generic_words_are_stopwords() {
        let text = "It’s. It's. It’s. It's. It’s. \
                    I'm. I'm. I'm. I'm. I'm. \
                    Don't. Don't. Don't. Don't. Don't. \
                    She's. She's. She's. She's. She's. \
                    something something something something something \
                    anything anything anything anything anything \
                    thing thing thing thing thing \
                    just just just just just very very very very very";
        assert!(repeated_words(text).is_empty());
    }

    #[test]
    fn proper_names_and_titles_are_never_above_low() {
        let text = "I saw Harry Potter. ".repeat(10);
        let result = analyze(&text);
        for word in ["harry", "potter"] {
            let item = result
                .words
                .iter()
                .find(|item| item.word == word)
                .expect("proper word reported");
            assert_eq!(item.severity, RepetitionSeverity::Low, "{word}");
        }
        let name = result
            .phrases
            .iter()
            .find(|item| item.phrase == "harry potter")
            .expect("proper name reported");
        assert_eq!(name.severity, RepetitionSeverity::Low);

        let title_text = "I read The Gadfly. ".repeat(8);
        let title_result = analyze(&title_text);
        let gadfly = title_result
            .words
            .iter()
            .find(|item| item.word == "gadfly")
            .expect("title word reported");
        assert_eq!(gadfly.count, 8);
        assert_eq!(gadfly.severity, RepetitionSeverity::Low);
    }

    #[test]
    fn repeated_phrases_include_two_word_proper_names_but_not_common_pairs() {
        let text = "I read The Gadfly today. Everyone loves The Gadfly. \
                    It is the best of the bunch and one of the finest.";
        let result = repeated_phrases(text);
        let title = result
            .iter()
            .find(|item| item.phrase == "gadfly")
            .expect("expected two-word title to be reported without The");
        assert_eq!(title.count, 2);
        assert_eq!(title.severity, RepetitionSeverity::Low);
        assert!(!result.iter().any(|item| item.phrase == "the gadfly"));
        assert!(!result.iter().any(|item| item.phrase == "of the"));

        let names = repeated_phrases("Harry Potter met Harry Potter in New York.");
        assert!(names.iter().any(|item| item.phrase == "harry potter"));
        assert!(!names.iter().any(|item| item.phrase == "new york"));

        // "The" plus a name counts as the same name, not a separate phrase.
        let merged = repeated_phrases(
            "I read The Great Gatsby. She read Great Gatsby. We discussed The Great Gatsby.",
        );
        let name = merged
            .iter()
            .find(|item| item.phrase == "great gatsby")
            .expect("canonical name reported");
        assert_eq!(name.count, 3);
        assert!(!merged.iter().any(|item| item.phrase == "the great gatsby"));
    }

    #[test]
    fn repeated_phrases_prefer_longest_match() {
        let result = repeated_phrases("when I was little and when I was little again");
        let phrase = result
            .iter()
            .find(|item| item.phrase == "when i was little")
            .unwrap();
        assert_eq!(phrase.count, 2);
        assert!(!result.iter().any(|item| item.phrase == "when i was"));
    }

    #[test]
    fn review_items_only_include_medium_and_high_with_sentences() {
        let text = "Echo one. Echo two. Echo three. Echo four. Echo five. Echo six.";
        let result = analyze(text);
        let item = result
            .words
            .iter()
            .find(|item| item.word == "echo")
            .unwrap();
        assert_eq!(item.severity, RepetitionSeverity::Medium);

        let items = review_prompt_items(text, &result);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "word:echo");
        assert_eq!(items[0].kind, "word");
        assert_eq!(items[0].term, "echo");
        assert_eq!(items[0].count, 6);
        assert_eq!(items[0].severity, RepetitionSeverity::Medium);
        assert_eq!(
            items[0].sentences,
            vec![
                "Echo one.",
                "Echo two.",
                "Echo three.",
                "Echo four.",
                "Echo five.",
                "Echo six.",
            ]
        );

        let low_only = review_prompt_items("cat cat cat dog.", &analyze("cat cat cat dog."));
        assert!(low_only.is_empty());
    }

    #[test]
    fn review_items_include_repeated_phrases_with_sentence_context() {
        let text = "Bright lantern glows softly. Bright lantern glows softly. \
                    Bright lantern glows softly. Bright lantern glows softly. \
                    Bright lantern glows softly.";
        let result = analyze(text);
        let items = review_prompt_items(text, &result);
        let phrase = items
            .iter()
            .find(|item| item.id == "phrase:bright lantern glows softly")
            .expect("phrase review item");
        assert_eq!(phrase.kind, "phrase");
        assert_eq!(phrase.count, 5);
        assert_eq!(phrase.severity, RepetitionSeverity::Medium);
        assert_eq!(phrase.sentences, vec!["Bright lantern glows softly."]);
    }

    #[test]
    fn apply_review_downgrades_intentional_and_keeps_distracting() {
        let result = RepetitionResult {
            words: vec![
                RepeatedWord {
                    word: "high".to_owned(),
                    count: 8,
                    occurrences: vec![],
                    severity: RepetitionSeverity::High,
                    verdict: None,
                    reason: None,
                },
                RepeatedWord {
                    word: "medium".to_owned(),
                    count: 5,
                    occurrences: vec![],
                    severity: RepetitionSeverity::Medium,
                    verdict: None,
                    reason: None,
                },
                RepeatedWord {
                    word: "low".to_owned(),
                    count: 3,
                    occurrences: vec![],
                    severity: RepetitionSeverity::Low,
                    verdict: None,
                    reason: None,
                },
            ],
            phrases: vec![RepeatedPhrase {
                phrase: "stay put".to_owned(),
                count: 6,
                occurrences: vec![],
                severity: RepetitionSeverity::Medium,
                verdict: None,
                reason: None,
            }],
        };
        let verdicts = vec![
            RepetitionReviewVerdict {
                id: "word:high".to_owned(),
                verdict: RepetitionVerdict::Intentional,
                reason: "Builds emphasis.".to_owned(),
            },
            RepetitionReviewVerdict {
                id: "word:medium".to_owned(),
                verdict: RepetitionVerdict::Intentional,
                reason: "Rhythmic refrain.".to_owned(),
            },
            RepetitionReviewVerdict {
                id: "phrase:stay put".to_owned(),
                verdict: RepetitionVerdict::Distracting,
                reason: "Needs variation.".to_owned(),
            },
        ];
        let adjusted = apply_review(result, &verdicts).unwrap();
        assert_eq!(adjusted.words[0].severity, RepetitionSeverity::Medium);
        assert_eq!(
            adjusted.words[0].verdict,
            Some(RepetitionVerdict::Intentional)
        );
        assert_eq!(adjusted.words[0].reason.as_deref(), Some("Builds emphasis."));
        assert_eq!(adjusted.words[1].severity, RepetitionSeverity::Low);
        assert_eq!(
            adjusted.words[1].verdict,
            Some(RepetitionVerdict::Intentional)
        );
        assert_eq!(adjusted.words[2].severity, RepetitionSeverity::Low);
        assert_eq!(adjusted.words[2].verdict, None);
        assert_eq!(adjusted.words[2].reason, None);
        assert_eq!(adjusted.phrases[0].severity, RepetitionSeverity::Medium);
        assert_eq!(
            adjusted.phrases[0].verdict,
            Some(RepetitionVerdict::Distracting)
        );
        assert_eq!(
            adjusted.phrases[0].reason.as_deref(),
            Some("Needs variation.")
        );
    }

    #[test]
    fn apply_review_rejects_missing_duplicate_or_unknown_ids() {
        let result = RepetitionResult {
            words: vec![RepeatedWord {
                word: "echo".to_owned(),
                count: 6,
                occurrences: vec![],
                severity: RepetitionSeverity::Medium,
                verdict: None,
                reason: None,
            }],
            phrases: vec![],
        };
        let missing = apply_review(result.clone(), &[]).unwrap_err();
        assert!(missing.contains("missing"), "{missing}");
        let unknown = apply_review(
            result.clone(),
            &[
                RepetitionReviewVerdict {
                    id: "word:echo".to_owned(),
                    verdict: RepetitionVerdict::Intentional,
                    reason: "Okay.".to_owned(),
                },
                RepetitionReviewVerdict {
                    id: "word:other".to_owned(),
                    verdict: RepetitionVerdict::Intentional,
                    reason: "Okay.".to_owned(),
                },
            ],
        )
        .unwrap_err();
        assert!(unknown.contains("unknown"), "{unknown}");
        let duplicate = apply_review(
            result,
            &[
                RepetitionReviewVerdict {
                    id: "word:echo".to_owned(),
                    verdict: RepetitionVerdict::Intentional,
                    reason: "Okay.".to_owned(),
                },
                RepetitionReviewVerdict {
                    id: "word:echo".to_owned(),
                    verdict: RepetitionVerdict::Distracting,
                    reason: "Not okay.".to_owned(),
                },
            ],
        )
        .unwrap_err();
        assert!(duplicate.contains("duplicate"), "{duplicate}");
    }

    #[test]
    fn empty_text_has_no_repetitions() {
        assert_eq!(
            analyze(""),
            RepetitionResult {
                words: vec![],
                phrases: vec![],
            }
        );
    }
}
