//! Automated red-flag detectors and post-edit linter reconciliation for Stage 3.
//!
//! These checks flag suspicious model changes in `experiments/out/summary.md`
//! and per-run `.json` metadata so manual review can focus quickly on likely
//! new errors or meaning changes.

use std::collections::{BTreeSet, HashSet};

use proofread_lib::analysis::stats::split_sentences;
use proofread_lib::analysis::words::words;
use proofread_lib::diff::Correction;
use proofread_lib::lint::{Category, Diagnostic, Severity};
use proofread_lib::offsets::utf16_to_byte;
use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedFlags {
    pub introduced_word_duplicates: Vec<String>,
    pub protected_span_touches: Vec<String>,
    pub polarity_or_intensifier_shifts: Vec<String>,
}

impl RedFlags {
    pub fn total(&self) -> usize {
        self.introduced_word_duplicates.len()
            + self.protected_span_touches.len()
            + self.polarity_or_intensifier_shifts.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissedLinterError {
    pub source: String,
    pub category: String,
    pub span: String,
    pub message: String,
    pub suggestions: Vec<String>,
}

fn immediate_word_duplicates(text: &str) -> Vec<String> {
    let tokens = words(text);
    let mut found = Vec::new();
    for pair in tokens.windows(2) {
        let a = pair[0].text.to_lowercase();
        let b = pair[1].text.to_lowercase();
        if a != b || a.chars().count() < 2 {
            continue;
        }
        let between = &text[pair[0].end..pair[1].start];
        // Immediate duplicate separated only by whitespace or a comma/whitespace.
        if between.chars().all(|ch| ch.is_whitespace() || ch == ',') {
            found.push(format!("{}{between}{}", pair[0].text, pair[1].text));
        }
    }
    found
}

/// Flag immediate repeated words present in `corrected` that were not already
/// present in `original` (e.g. `as, as`, `the the`).
pub fn introduced_word_duplicates(original: &str, corrected: &str) -> Vec<String> {
    let mut baseline: HashSet<String> = immediate_word_duplicates(original)
        .into_iter()
        .map(|item| item.to_lowercase())
        .collect();
    let mut introduced = Vec::new();
    for dup in immediate_word_duplicates(corrected) {
        let key = dup.to_lowercase();
        if !baseline.remove(&key) {
            introduced.push(dup);
        }
    }
    introduced
}

fn has_digit(text: &str) -> bool {
    text.chars().any(|ch| ch.is_ascii_digit())
}

fn has_url_or_email(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("www.")
        || (text.contains('@') && text.contains('.'))
}

fn has_inline_code(text: &str) -> bool {
    text.contains('`')
}

fn has_non_ascii_letter(text: &str) -> bool {
    text.chars().any(|ch| !ch.is_ascii() && ch.is_alphabetic())
}

/// Byte ranges strictly inside double-quoted spans (`"..."` or `“...”`).
fn double_quote_interior_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut open: Option<(usize, char)> = None;
    for (byte_idx, ch) in text.char_indices() {
        match (open, ch) {
            (None, '"') => open = Some((byte_idx + ch.len_utf8(), '"')),
            (None, '“') => open = Some((byte_idx + ch.len_utf8(), '”')),
            (Some((start, close)), current) if current == close => {
                if byte_idx > start {
                    ranges.push((start, byte_idx));
                }
                open = None;
            }
            _ => {}
        }
    }
    ranges
}

fn is_pure_quote_boundary_punctuation(orig: &str, replacement: &str) -> bool {
    let strip = |s: &str| {
        s.chars()
            .filter(|ch| !matches!(ch, '"' | '“' | '”' | ',' | '.' | ';' | ':' | '!' | '?'))
            .collect::<String>()
    };
    !orig.is_empty()
        && orig.chars().any(|ch| matches!(ch, '"' | '“' | '”'))
        && strip(orig) == strip(replacement)
}

/// Flag edits touching numbers, URLs/emails, code, diacritics or text strictly
/// inside direct double quotations.
pub fn protected_span_touches(original: &str, corrections: &[Correction]) -> Vec<String> {
    let quote_ranges = double_quote_interior_ranges(original);
    let mut touches = Vec::new();
    for correction in corrections {
        let orig = correction.orig.as_str();
        let repl = correction.replacement.as_str();
        if has_digit(orig) && !has_digit(repl) || (has_digit(orig) && orig != repl) {
            touches.push(format!("number: {orig:?} -> {repl:?}"));
            continue;
        }
        if has_url_or_email(orig) {
            touches.push(format!("url/email: {orig:?} -> {repl:?}"));
            continue;
        }
        if has_inline_code(orig) {
            touches.push(format!("code: {orig:?} -> {repl:?}"));
            continue;
        }
        if has_non_ascii_letter(orig) && orig != repl {
            touches.push(format!("diacritic: {orig:?} -> {repl:?}"));
            continue;
        }
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        let inside_quote = quote_ranges
            .iter()
            .any(|&(q_start, q_end)| start >= q_start && end <= q_end && start < q_end);
        if inside_quote && !is_pure_quote_boundary_punctuation(orig, repl) {
            touches.push(format!("quote-interior: {orig:?} -> {repl:?}"));
        }
    }
    touches
}

const POLARITY_TOKENS: &[&str] = &[
    "not", "never", "no", "none", "neither", "nor", "without", "nobody", "nothing", "nowhere",
];

const INTENSIFIER_TOKENS: &[&str] = &[
    "very", "really", "quite", "somewhat", "barely", "hardly", "scarcely", "almost", "only",
    "merely", "completely", "entirely", "utterly",
];

fn word_multiset_counts(text: &str, vocab: &[&str]) -> BTreeSet<(String, usize)> {
    let lowered: Vec<String> = words(text)
        .into_iter()
        .map(|w| w.text.to_lowercase())
        .collect();
    let mut set = BTreeSet::new();
    for &term in vocab {
        let count = lowered
            .iter()
            .filter(|token| {
                *token == term || (term == "not" && token.ends_with("n't") || token.ends_with("n’t"))
            })
            .count();
        if count > 0 {
            set.insert((term.to_owned(), count));
        }
    }
    set
}

/// Flag edits that add/remove negation or drop/swap key intensifiers/qualifiers
/// (e.g. `not very good` -> `not excellent`).
pub fn polarity_or_intensifier_shifts(corrections: &[Correction]) -> Vec<String> {
    let mut shifts = Vec::new();
    for correction in corrections {
        let orig_pol = word_multiset_counts(&correction.orig, POLARITY_TOKENS);
        let repl_pol = word_multiset_counts(&correction.replacement, POLARITY_TOKENS);
        if orig_pol != repl_pol {
            shifts.push(format!(
                "polarity: {:?} -> {:?}",
                correction.orig, correction.replacement
            ));
            continue;
        }
        let orig_int = word_multiset_counts(&correction.orig, INTENSIFIER_TOKENS);
        let repl_int = word_multiset_counts(&correction.replacement, INTENSIFIER_TOKENS);
        if orig_int != repl_int {
            shifts.push(format!(
                "intensifier: {:?} -> {:?}",
                correction.orig, correction.replacement
            ));
        }
    }
    shifts
}

pub fn detect_red_flags(original: &str, corrected: &str, corrections: &[Correction]) -> RedFlags {
    RedFlags {
        introduced_word_duplicates: introduced_word_duplicates(original, corrected),
        protected_span_touches: protected_span_touches(original, corrections),
        polarity_or_intensifier_shifts: polarity_or_intensifier_shifts(corrections),
    }
}

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start >= end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

/// Post-edit linter reconciliation: find high-confidence substantive Stage A
/// errors (Spelling / Grammar at Warning or Error severity) that still persist
/// on the corrected text after the model ran.
pub fn missed_substantive_linter_errors(
    original: &str,
    corrected: &str,
    original_diagnostics: &[Diagnostic],
    corrected_diagnostics: &[Diagnostic],
) -> Vec<MissedLinterError> {
    let is_substantive = |diagnostic: &Diagnostic| {
        matches!(diagnostic.category, Category::Spelling | Category::Grammar)
            && matches!(diagnostic.severity, Severity::Warning | Severity::Error)
    };

    let mut orig_keys: HashSet<(Category, String, String)> = HashSet::new();
    for diagnostic in original_diagnostics.iter().filter(|d| is_substantive(d)) {
        let span = utf16_slice(original, diagnostic.start, diagnostic.end);
        orig_keys.insert((diagnostic.category, span, diagnostic.message.clone()));
    }

    let mut missed = Vec::new();
    for diagnostic in corrected_diagnostics.iter().filter(|d| is_substantive(d)) {
        let span = utf16_slice(corrected, diagnostic.start, diagnostic.end);
        let key = (diagnostic.category, span.clone(), diagnostic.message.clone());
        if orig_keys.contains(&key) {
            missed.push(MissedLinterError {
                source: format!("{:?}", diagnostic.source),
                category: format!("{:?}", diagnostic.category),
                span,
                message: diagnostic.message.clone(),
                suggestions: diagnostic
                    .suggestions
                    .iter()
                    .map(|s| s.replacement.clone())
                    .collect(),
            });
        }
    }
    missed
}

/// Compute run-to-run instability across multiple output texts for the same
/// input: `(unique_outputs, unstable_sentences)`.
pub fn run_instability(outputs: &[String]) -> (usize, usize) {
    if outputs.is_empty() {
        return (0, 0);
    }
    let unique_outputs: HashSet<&str> = outputs.iter().map(String::as_str).collect();
    if unique_outputs.len() <= 1 {
        return (unique_outputs.len(), 0);
    }
    let per_run_sentences: Vec<Vec<String>> =
        outputs.iter().map(|text| split_sentences(text)).collect();
    let max_len = per_run_sentences.iter().map(Vec::len).max().unwrap_or(0);
    let mut unstable_sentences = 0usize;
    for index in 0..max_len {
        let first = per_run_sentences[0].get(index).map(String::as_str);
        if per_run_sentences[1..]
            .iter()
            .any(|sentences| sentences.get(index).map(String::as_str) != first)
        {
            unstable_sentences += 1;
        }
    }
    (unique_outputs.len(), unstable_sentences)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proofread_lib::diff::diff_corrections;

    #[test]
    fn flags_introduced_word_duplicates_only() {
        let orig = "He said that that was fine, as I said.";
        let corr = "He said that that was fine, as, as I said.";
        assert_eq!(introduced_word_duplicates(orig, corr), vec!["as, as"]);
    }

    #[test]
    fn flags_protected_spans_but_allows_quote_boundary_punctuation() {
        let orig = "She wrote \"color is nice,\" and paid £12.50 at https://example.org to Grgić.";
        let corr = "She wrote \"colour is nice\", and paid £13.50 at https://example.com to Grgic.";
        let diff = diff_corrections(orig, corr, &[]);
        let touches = protected_span_touches(orig, &diff.corrections);
        assert!(touches.iter().any(|t| t.starts_with("quote-interior:")), "{touches:?}");
        assert!(touches.iter().any(|t| t.starts_with("number:")), "{touches:?}");
        assert!(touches.iter().any(|t| t.starts_with("diacritic:")), "{touches:?}");

        let orig_punct = "He was a “writer,” not a critic.";
        let corr_punct = "He was a “writer”, not a critic.";
        let diff_punct = diff_corrections(orig_punct, corr_punct, &[]);
        assert!(protected_span_touches(orig_punct, &diff_punct.corrections).is_empty());
    }

    #[test]
    fn flags_polarity_and_intensifier_shifts() {
        let orig = "They were not very good.";
        let corr = "They were not excellent.";
        let diff = diff_corrections(orig, corr, &[]);
        let shifts = polarity_or_intensifier_shifts(&diff.corrections);
        assert!(!shifts.is_empty(), "{shifts:?}");
    }

    #[test]
    fn run_instability_counts_unique_outputs_and_differing_sentences() {
        let a = "One. Two. Three.".to_owned();
        let b = "One. Two changed. Three.".to_owned();
        assert_eq!(run_instability(&[a.clone(), a.clone(), a.clone()]), (1, 0));
        assert_eq!(run_instability(&[a.clone(), b, a]), (2, 1));
    }
}
