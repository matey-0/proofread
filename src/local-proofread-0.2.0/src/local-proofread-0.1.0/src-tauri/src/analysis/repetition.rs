use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::offsets::byte_to_utf16;

use super::words::{lowercase_word, words};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum RepetitionSeverity {
    Low,
    Medium,
    High,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepeatedPhrase {
    pub phrase: String,
    pub count: usize,
    pub occurrences: Vec<Occurrence>,
    pub severity: RepetitionSeverity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct RepetitionResult {
    pub words: Vec<RepeatedWord>,
    pub phrases: Vec<RepeatedPhrase>,
}

const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "after",
    "again",
    "against",
    "all",
    "am",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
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
    "could",
    "did",
    "do",
    "does",
    "doing",
    "down",
    "during",
    "each",
    "few",
    "for",
    "from",
    "further",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "herself",
    "him",
    "himself",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "itself",
    "just",
    "me",
    "more",
    "most",
    "my",
    "myself",
    "no",
    "nor",
    "not",
    "now",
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
    "same",
    "she",
    "should",
    "so",
    "some",
    "such",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "themselves",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "through",
    "to",
    "too",
    "under",
    "until",
    "up",
    "very",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "whom",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "yourself",
    "yourselves",
];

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

fn severity(count: usize) -> RepetitionSeverity {
    // 3-4 uses are always Low, 5-7 Medium and 8+ High.
    if count >= 8 {
        RepetitionSeverity::High
    } else if count >= 5 {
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

pub fn repeated_words(text: &str) -> Vec<RepeatedWord> {
    let words = words(text);
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, word) in words.iter().enumerate() {
        let lowercase = lowercase_word(word.text);
        if STOPWORDS.contains(&lowercase.as_str()) {
            continue;
        }
        groups
            .entry(lemma_lite(&lowercase))
            .or_default()
            .push(index);
    }

    let mut result: Vec<_> = groups
        .into_iter()
        .filter(|(_, indexes)| indexes.len() >= 3)
        .map(|(_lemma, indexes)| {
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
                severity: severity(indexes.len()),
            }
        })
        .collect();
    result.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
    result
}

pub fn repeated_phrases(text: &str) -> Vec<RepeatedPhrase> {
    let words = words(text);
    let keys: Vec<String> = words.iter().map(|word| lowercase_word(word.text)).collect();
    let mut groups: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for length in (3..=6).rev() {
        if words.len() < length {
            continue;
        }
        for start in 0..=words.len() - length {
            groups
                .entry(keys[start..start + length].to_vec())
                .or_default()
                .push(start);
        }
    }

    let mut candidates: Vec<(usize, bool, Vec<String>, Vec<usize>)> = groups
        .into_iter()
        .filter(|(_, indexes)| indexes.len() >= 2)
        .map(|(key, indexes)| (key.len(), false, key, indexes))
        .collect();

    if words.len() >= 2 {
        let mut bigrams: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
        let mut proper_counts: HashMap<Vec<String>, usize> = HashMap::new();
        for start in 0..=words.len() - 2 {
            let key = keys[start..start + 2].to_vec();
            bigrams.entry(key.clone()).or_default().push(start);
            let both_stopwords = STOPWORDS.contains(&keys[start].as_str())
                && STOPWORDS.contains(&keys[start + 1].as_str());
            if starts_uppercase(words[start].text)
                && starts_uppercase(words[start + 1].text)
                && !both_stopwords
            {
                *proper_counts.entry(key).or_default() += 1;
            }
        }
        candidates.extend(bigrams.into_iter().filter_map(|(key, indexes)| {
            let proper = proper_counts.get(&key).copied().unwrap_or(0);
            (indexes.len() >= 2 && proper >= 2).then_some((2, true, key, indexes))
        }));
    }

    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.3.len().cmp(&a.3.len()))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut claimed = vec![false; words.len()];
    let mut phrases = Vec::new();
    for (length, is_proper_name, key, indexes) in candidates {
        if !is_proper_name
            && indexes.iter().any(|&index| {
                claimed[index..index + length]
                    .iter()
                    .any(|claimed| *claimed)
            })
        {
            continue;
        }
        if !is_proper_name {
            for &index in &indexes {
                claimed[index..index + length].fill(true);
            }
        }
        let occurrences = indexes
            .iter()
            .map(|&index| occurrence(text, words[index].start, words[index + length - 1].end))
            .collect();
        phrases.push(RepeatedPhrase {
            phrase: key.join(" "),
            count: indexes.len(),
            occurrences,
            severity: severity(indexes.len()),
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

pub fn analyze(text: &str) -> RepetitionResult {
    RepetitionResult {
        words: repeated_words(text),
        phrases: repeated_phrases(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn repeated_phrases_include_two_word_proper_names_but_not_common_pairs() {
        let text = "I read The Gadfly today. Everyone loves The Gadfly. \
                    It is the best of the bunch and one of the finest.";
        let result = repeated_phrases(text);
        let title = result
            .iter()
            .find(|item| item.phrase == "the gadfly")
            .expect("expected two-word title to be reported");
        assert_eq!(title.count, 2);
        assert_eq!(title.severity, RepetitionSeverity::Low);
        assert!(!result.iter().any(|item| item.phrase == "of the"));

        let names = repeated_phrases("Harry Potter met Harry Potter in New York.");
        assert!(names.iter().any(|item| item.phrase == "harry potter"));
        assert!(!names.iter().any(|item| item.phrase == "new york"));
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
