//! Local heuristics for the Stage 3 variant (e): flag sentences that may be
//! hard to read (very long, many nominalisations, stacked hedges). These are
//! hints only and may be intentional style, so the prompt says so.

use std::collections::BTreeSet;

use proofread_lib::analysis::stats::split_sentences;
use proofread_lib::analysis::words::words;

pub const VERY_LONG_WORDS: usize = 40;
pub const MANY_NOMINALISATIONS: usize = 3;
pub const STACKED_HEDGES: usize = 2;

const NOMINALISATION_SUFFIXES: &[&str] = &[
    "isation", "ization", "tion", "sion", "ment", "ness", "ity", "ance", "ence", "ism", "ship",
    "hood", "ure",
];

const SINGLE_HEDGES: &[&str] = &[
    "may",
    "might",
    "could",
    "perhaps",
    "possibly",
    "probably",
    "likely",
    "seemingly",
    "apparently",
    "arguably",
    "somewhat",
    "maybe",
    "presumably",
    "evidently",
    "seem",
    "seems",
    "seemed",
    "appear",
    "appears",
    "appeared",
    "suggest",
    "suggests",
    "suggested",
];

const PHRASE_HEDGES: &[&str] = &[
    "sort of",
    "kind of",
    "i think",
    "i suppose",
    "in some ways",
    "to some extent",
    "more or less",
    "tend to",
    "tends to",
    "tended to",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HardFlag {
    VeryLong { words: usize },
    ManyNominalisations { terms: Vec<String> },
    StackedHedges { hedges: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardSentenceHint {
    /// 1-based sentence number inside the text passed to `detect_hard_sentences`.
    pub number: usize,
    pub sentence: String,
    pub flags: Vec<HardFlag>,
}

fn token_lower(token: &str) -> String {
    token
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_lowercase()
}

fn nominalisations(sentence: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    for word in words(sentence) {
        let lower = token_lower(word.text);
        if lower.chars().count() < 6 {
            continue;
        }
        if NOMINALISATION_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
        {
            found.insert(lower);
        }
    }
    found.into_iter().collect()
}

fn hedges(sentence: &str) -> Vec<String> {
    let lowered: Vec<String> = words(sentence)
        .into_iter()
        .map(|word| token_lower(word.text))
        .collect();
    let mut found = Vec::new();
    let mut consumed = vec![false; lowered.len()];
    for phrase in PHRASE_HEDGES {
        let parts: Vec<&str> = phrase.split_whitespace().collect();
        let mut index = 0;
        while index + parts.len() <= lowered.len() {
            let matches = parts
                .iter()
                .enumerate()
                .all(|(offset, part)| lowered[index + offset] == *part);
            if matches
                && !consumed[index..index + parts.len()]
                    .iter()
                    .any(|used| *used)
            {
                for used in &mut consumed[index..index + parts.len()] {
                    *used = true;
                }
                found.push((*phrase).to_owned());
                index += parts.len();
            } else {
                index += 1;
            }
        }
    }
    for (index, word) in lowered.iter().enumerate() {
        if !consumed[index] && SINGLE_HEDGES.contains(&word.as_str()) {
            found.push(word.clone());
        }
    }
    found
}

fn dedupe_preserve_order(values: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for value in values {
        if !out.iter().any(|existing| existing == &value) {
            out.push(value);
        }
    }
    out
}

pub fn detect_hard_sentences(text: &str) -> Vec<HardSentenceHint> {
    let mut hints = Vec::new();
    for (index, sentence) in split_sentences(text).into_iter().enumerate() {
        let word_count = words(&sentence).len();
        let mut flags = Vec::new();
        if word_count >= VERY_LONG_WORDS {
            flags.push(HardFlag::VeryLong { words: word_count });
        }
        let nouns = nominalisations(&sentence);
        if nouns.len() >= MANY_NOMINALISATIONS {
            flags.push(HardFlag::ManyNominalisations { terms: nouns });
        }
        let found_hedges = hedges(&sentence);
        if found_hedges.len() >= STACKED_HEDGES {
            flags.push(HardFlag::StackedHedges {
                hedges: dedupe_preserve_order(found_hedges),
            });
        }
        if !flags.is_empty() {
            hints.push(HardSentenceHint {
                number: index + 1,
                sentence,
                flags,
            });
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_plain_sentence_is_not_flagged() {
        assert!(detect_hard_sentences("The cat sat on the mat.").is_empty());
    }

    #[test]
    fn flags_long_nominalised_and_hedged_sentences() {
        let long = format!("{} end.", vec!["word"; 40].join(" "));
        let hints = detect_hard_sentences(&long);
        assert_eq!(hints.len(), 1);
        assert!(matches!(
            hints[0].flags[0],
            HardFlag::VeryLong { words: 41 }
        ));

        let nouns = "The organisation, implementation and assessment were discussed.";
        let hints = detect_hard_sentences(nouns);
        assert_eq!(hints.len(), 1);
        assert!(matches!(
            hints[0].flags[0],
            HardFlag::ManyNominalisations { .. }
        ));

        let hedged = "It might perhaps be sort of late.";
        let hints = detect_hard_sentences(hedged);
        assert_eq!(hints.len(), 1);
        assert!(matches!(hints[0].flags[0], HardFlag::StackedHedges { .. }));
    }
}
