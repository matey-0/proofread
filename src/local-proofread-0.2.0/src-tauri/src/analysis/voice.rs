use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::stats::split_sentences;
use super::words::{lowercase_word, words};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct VoiceStats {
    pub active_percent: f64,
    pub passive_percent: f64,
    pub active_sentences: usize,
    pub passive_sentences: usize,
    pub passive_constructions: usize,
}

const BE_FORMS: &[&str] = &["am", "is", "are", "was", "were", "be", "been", "being"];

const IRREGULAR_PARTICIPLES: &[&str] = &[
    "born",
    "beaten",
    "become",
    "begun",
    "bent",
    "bitten",
    "blown",
    "broken",
    "brought",
    "built",
    "bought",
    "caught",
    "chosen",
    "cut",
    "done",
    "drawn",
    "driven",
    "eaten",
    "fallen",
    "fed",
    "felt",
    "fought",
    "found",
    "forgotten",
    "frozen",
    "given",
    "gone",
    "grown",
    "heard",
    "held",
    "hidden",
    "hit",
    "kept",
    "known",
    "laid",
    "led",
    "left",
    "lent",
    "let",
    "lost",
    "made",
    "meant",
    "met",
    "paid",
    "put",
    "read",
    "said",
    "seen",
    "sent",
    "set",
    "shown",
    "shut",
    "sold",
    "spent",
    "split",
    "spoken",
    "spread",
    "stolen",
    "struck",
    "sung",
    "sunk",
    "taken",
    "taught",
    "thought",
    "thrown",
    "told",
    "torn",
    "understood",
    "worn",
    "won",
    "written",
];

const PARTICIPLE_ADVERBS: &[&str] = &[
    "not", "never", "also", "often", "always", "already", "still",
];

fn is_participle(word: &str) -> bool {
    if IRREGULAR_PARTICIPLES.contains(&word) {
        return true;
    }
    word.len() > 3
        && word.ends_with("ed")
        && ![
            "need", "feed", "seed", "speed", "proceed", "exceed", "succeed",
        ]
        .contains(&word)
}

fn passive_constructions(sentence: &str) -> usize {
    let tokens: Vec<String> = words(sentence)
        .into_iter()
        .map(|word| lowercase_word(word.text))
        .collect();
    let mut count = 0usize;
    let mut index = 0usize;
    while index < tokens.len() {
        if !BE_FORMS.contains(&tokens[index].as_str()) {
            index += 1;
            continue;
        }
        let mut lookahead = index + 1;
        let mut skipped = 0usize;
        while lookahead < tokens.len() && skipped < 2 {
            let token = tokens[lookahead].as_str();
            if PARTICIPLE_ADVERBS.contains(&token) || token.ends_with("ly") {
                lookahead += 1;
                skipped += 1;
                continue;
            }
            break;
        }
        if lookahead < tokens.len() && is_participle(&tokens[lookahead]) {
            count += 1;
            index = lookahead + 1;
        } else {
            index += 1;
        }
    }
    count
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn analyze(text: &str) -> VoiceStats {
    let sentences = split_sentences(text);
    let total = sentences.len();
    let mut passive_sentences = 0usize;
    let mut passive_constructions_count = 0usize;
    for sentence in &sentences {
        let constructions = passive_constructions(sentence);
        if constructions > 0 {
            passive_sentences += 1;
            passive_constructions_count += constructions;
        }
    }
    let active_sentences = total.saturating_sub(passive_sentences);
    let active_percent = if total == 0 {
        0.0
    } else {
        round1(active_sentences as f64 / total as f64 * 100.0)
    };
    let passive_percent = if total == 0 {
        0.0
    } else {
        round1(passive_sentences as f64 / total as f64 * 100.0)
    };
    VoiceStats {
        active_percent,
        passive_percent,
        active_sentences,
        passive_sentences,
        passive_constructions: passive_constructions_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_has_zero_counts() {
        assert_eq!(
            analyze(""),
            VoiceStats {
                active_percent: 0.0,
                passive_percent: 0.0,
                active_sentences: 0,
                passive_sentences: 0,
                passive_constructions: 0,
            }
        );
    }

    #[test]
    fn detects_be_plus_past_participle() {
        let stats = analyze("The ball was thrown by the boy. The cat sat.");
        assert_eq!(stats.passive_sentences, 1);
        assert_eq!(stats.active_sentences, 1);
        assert_eq!(stats.passive_percent, 50.0);
        assert_eq!(stats.active_percent, 50.0);
        assert_eq!(stats.passive_constructions, 1);
    }

    #[test]
    fn detects_irregular_and_adverb_separated_participles() {
        let stats = analyze(
            "The report has been carefully reviewed. Mistakes were found. The sky is blue.",
        );
        assert_eq!(stats.passive_sentences, 2);
        assert_eq!(stats.active_sentences, 1);
        assert_eq!(stats.passive_constructions, 2);
    }

    #[test]
    fn be_plus_adjective_is_not_misread_as_passive() {
        let stats = analyze("The sky is blue. She is happy.");
        assert_eq!(stats.passive_sentences, 0);
        assert_eq!(stats.active_percent, 100.0);
    }
}
