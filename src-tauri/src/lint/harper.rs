use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use harper_core::linting::{Lint, LintGroup, LintKind, Linter, Suggestion};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::{Dictionary, FstDictionary};
use harper_core::{Dialect, Document};

use crate::offsets::OffsetIndex;
use crate::presets::Language;

use super::{Category, Diagnostic, DiagnosticSource, DiagnosticSuggestion, Severity};

pub fn dialect_for(language: Language) -> Dialect {
    match language {
        Language::EnGb => Dialect::British,
        Language::EnUs => Dialect::American,
        Language::EnCa => Dialect::Canadian,
        Language::EnAu => Dialect::Australian,
    }
}

pub fn category_for(kind: LintKind) -> Category {
    match kind {
        LintKind::Spelling | LintKind::Typo => Category::Spelling,
        LintKind::Punctuation | LintKind::Formatting => Category::Punctuation,
        LintKind::Capitalization => Category::Capitalisation,
        LintKind::Style
        | LintKind::Enhancement
        | LintKind::Readability
        | LintKind::Redundancy
        | LintKind::Repetition => Category::Style,
        _ => Category::Grammar,
    }
}

pub fn severity_for(kind: LintKind) -> Severity {
    match kind {
        LintKind::Spelling
        | LintKind::Typo
        | LintKind::Agreement
        | LintKind::BoundaryError
        | LintKind::Eggcorn
        | LintKind::Grammar
        | LintKind::Malapropism
        | LintKind::Usage
        | LintKind::WordChoice
        | LintKind::WordOrder => Severity::Warning,
        _ => Severity::Suggestion,
    }
}

fn suggestions_for(lint: &Lint, source: &[char]) -> Vec<DiagnosticSuggestion> {
    let span_text = lint.get_str(source);
    let mut suggestions = Vec::new();
    for suggestion in &lint.suggestions {
        let (label, replacement) = match suggestion {
            Suggestion::ReplaceWith(chars) => {
                let replacement: String = chars.iter().collect();
                (replacement.clone(), replacement)
            }
            Suggestion::Remove => ("Remove".to_owned(), String::new()),
            Suggestion::InsertAfter(chars) => {
                let inserted: String = chars.iter().collect();
                let replacement = format!("{span_text}{inserted}");
                (format!("Insert “{inserted}”"), replacement)
            }
        };
        if !suggestions
            .iter()
            .any(|existing: &DiagnosticSuggestion| existing.replacement == replacement)
        {
            suggestions.push(DiagnosticSuggestion { label, replacement });
        }
    }
    suggestions
}

/// Cached lint groups per dialect. Harper's lint group keeps per-chunk caches
/// and costs several milliseconds to construct, so reusing one per language
/// makes repeated linting much faster while typing.
fn lint_groups() -> &'static Mutex<HashMap<Language, LintGroup>> {
    static GROUPS: OnceLock<Mutex<HashMap<Language, LintGroup>>> = OnceLock::new();
    GROUPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// True when the lint only changes the first letter of the flagged word from
/// lowercase to uppercase, which is what `SentenceCapitalization` proposes.
fn is_plain_first_letter_capitalisation(lint: &Lint, source: &[char]) -> bool {
    if lint.lint_kind != LintKind::Capitalization || lint.suggestions.len() != 1 {
        return false;
    }
    let flagged = lint.get_str(source);
    let mut chars = flagged.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_lowercase() {
        return false;
    }
    let mut expected = first.to_uppercase().collect::<String>();
    expected.push_str(chars.as_str());
    matches!(&lint.suggestions[0], Suggestion::ReplaceWith(replacement)
        if replacement.iter().collect::<String>() == expected)
}

/// Harper's `SentenceCapitalization` proposes a blind first-letter uppercase
/// even when the first word of a sentence is not a word at all (for example
/// `tiths` → `Tiths`). Meanwhile `SpellCheck` can skip that span, leaving only
/// the bogus capitalisation hint.
///
/// When a plain capitalisation lint flags a word missing from the curated
/// dictionary, replace it with a suggestion-less `Spelling` lint so the word is
/// reported as an unrecognised word rather than a capitalisation error. Basic
/// mode then shows a needs-review card and the LLM is asked to infer the real
/// word from context instead of echoing `Tiths`.
fn amend_blind_capitalisation(lints: &mut [Lint], source: &[char]) {
    let dictionary = FstDictionary::curated();
    for lint in lints.iter_mut() {
        if !is_plain_first_letter_capitalisation(lint, source) {
            continue;
        }
        let flagged: String = lint.get_str(source).chars().collect();
        if dictionary.contains_word_str(&flagged)
            || dictionary.contains_word_str(&flagged.to_lowercase())
        {
            continue;
        }
        lint.lint_kind = LintKind::Spelling;
        lint.suggestions.clear();
        lint.priority = 31;
        lint.message = format!(
            "“{flagged}” is not a recognised word, and the sentence starts here. Choose a real word that fits the sentence."
        );
    }
}

/// Keep distinct lints that overlap the same span instead of discarding all but
/// one. Deduplicate only identical span + lint kind pairs and order by span,
/// then longer span first, then substantive categories before capitalisation
/// and style.
fn dedupe_and_order_lints(lints: &mut Vec<Lint>) {
    fn category_rank(kind: LintKind) -> u8 {
        match kind {
            LintKind::Spelling | LintKind::Typo => 0,
            LintKind::Grammar | LintKind::Agreement | LintKind::WordOrder => 1,
            LintKind::Capitalization => 2,
            LintKind::Punctuation | LintKind::Formatting => 3,
            _ => 4,
        }
    }

    lints.sort_by_key(|lint| {
        (
            lint.span.start,
            std::cmp::Reverse(lint.span.end),
            category_rank(lint.lint_kind),
            lint.priority,
        )
    });
    lints.dedup_by(|later, earlier| {
        later.span == earlier.span && later.lint_kind == earlier.lint_kind
    });
}

/// Lint plain text in-process with Harper.
///
/// Harper spans are character indices with an exclusive end; they are converted
/// to UTF-16 code unit offsets here.
pub fn lint(text: &str, language: Language) -> Vec<Diagnostic> {
    if text.trim().is_empty() {
        return Vec::new();
    }

    let document = Document::new_curated(text, &PlainEnglish);
    let offsets = OffsetIndex::new(text);
    let source_chars = document.get_source();
    let mut lints = {
        let mut groups = lint_groups()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let group = groups.entry(language).or_insert_with(|| {
            LintGroup::new_curated(FstDictionary::curated(), dialect_for(language))
        });
        group.lint(&document)
    };
    amend_blind_capitalisation(&mut lints, source_chars);
    dedupe_and_order_lints(&mut lints);

    lints
        .into_iter()
        .map(|lint| {
            let (start, end) = offsets.utf16_range_from_char(lint.span.start, lint.span.end);
            Diagnostic {
                source: DiagnosticSource::Harper,
                start,
                end,
                category: category_for(lint.lint_kind),
                suggestions: suggestions_for(&lint, source_chars),
                message: lint.message,
                severity: severity_for(lint.lint_kind),
                rule: None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_slice(text: &str, start: usize, end: usize) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[start..end]).unwrap()
    }

    #[test]
    fn dialect_follows_language() {
        assert_eq!(dialect_for(Language::EnGb), Dialect::British);
        assert_eq!(dialect_for(Language::EnUs), Dialect::American);
        assert_eq!(dialect_for(Language::EnCa), Dialect::Canadian);
        assert_eq!(dialect_for(Language::EnAu), Dialect::Australian);
    }

    #[test]
    fn categories_map_to_ui_buckets() {
        assert_eq!(category_for(LintKind::Spelling), Category::Spelling);
        assert_eq!(category_for(LintKind::Typo), Category::Spelling);
        assert_eq!(category_for(LintKind::Grammar), Category::Grammar);
        assert_eq!(category_for(LintKind::WordOrder), Category::Grammar);
        assert_eq!(category_for(LintKind::Punctuation), Category::Punctuation);
        assert_eq!(
            category_for(LintKind::Capitalization),
            Category::Capitalisation
        );
        assert_eq!(category_for(LintKind::Style), Category::Style);
        assert_eq!(category_for(LintKind::Readability), Category::Style);
    }

    #[test]
    fn lint_returns_utf16_offsets_for_emoji_and_combining_text() {
        let text = "😀 This is teh best.";
        let diagnostics = lint(text, Language::EnGb);
        let typo = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "teh")
            .expect("expected a diagnostic for 'teh'");
        assert_eq!(typo.start, 11);
        assert_eq!(typo.end, 14);
        assert_eq!(typo.source, DiagnosticSource::Harper);
        assert_eq!(typo.category, Category::Spelling);
        assert!(
            typo.suggestions
                .iter()
                .any(|suggestion| { suggestion.replacement == "the" && suggestion.label == "the" })
        );

        let combining = "e\u{0301} teh dog.";
        let diagnostics = lint(combining, Language::EnGb);
        let typo = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(combining, diagnostic.start, diagnostic.end) == "teh")
            .expect("expected a diagnostic for 'teh'");
        assert_eq!(typo.start, 3);
        assert_eq!(typo.end, 6);
    }

    #[test]
    fn curly_quotes_and_dashes_keep_offsets_aligned() {
        let text = "It’s a test — but we dont mind.";
        let diagnostics = lint(text, Language::EnGb);
        let typo = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "dont")
            .expect("expected a diagnostic for 'dont'");
        let expected_start = "It’s a test — but we "
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();
        assert_eq!(typo.start, expected_start);
        assert_eq!(typo.end, expected_start + 4);
        assert!(
            typo.suggestions
                .iter()
                .any(|suggestion| suggestion.replacement == "don't"
                    || suggestion.replacement == "don’t"),
            "{:?}",
            typo.suggestions
        );
    }

    #[test]
    fn dialect_changes_spelling_diagnostics() {
        let text = "The colour is nice.";
        let british = lint(text, Language::EnGb);
        assert!(british.iter().all(|diagnostic| utf16_slice(
            text,
            diagnostic.start,
            diagnostic.end
        ) != "colour"));
        let american = lint(text, Language::EnUs);
        assert!(
            american.iter().any(|diagnostic| {
                utf16_slice(text, diagnostic.start, diagnostic.end) == "colour"
            })
        );
    }

    #[test]
    fn sentence_initial_non_word_is_reported_as_spelling_not_capitalisation() {
        let text = "tiths is a typo-ridden sentcince with many errors.";
        let diagnostics = lint(text, Language::EnGb);
        let first = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "tiths")
            .expect("expected a diagnostic for 'tiths'");
        assert_eq!(first.category, Category::Spelling, "{diagnostics:?}");
        assert_eq!(first.severity, Severity::Warning);
        assert!(
            first.suggestions.is_empty(),
            "must not offer a bogus capitalisation or doubtful spelling fix: {:?}",
            first.suggestions
        );
        assert!(
            first.message.contains("not a recognised word"),
            "{}",
            first.message
        );
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| !(diagnostic.category == Category::Capitalisation
                    && utf16_slice(text, diagnostic.start, diagnostic.end) == "tiths")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn sentence_initial_real_words_still_get_capitalisation() {
        let text = "hello world is a perfectly ordinary sentence with several words.";
        let diagnostics = lint(text, Language::EnGb);
        let capitalisation = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "hello")
            .expect("expected a capitalisation diagnostic for 'hello'");
        assert_eq!(capitalisation.category, Category::Capitalisation);
        assert_eq!(capitalisation.suggestions[0].replacement, "Hello");

        for text in ["i have a laptop.", "npm is a package manager."] {
            let diagnostics = lint(text, Language::EnGb);
            assert!(
                diagnostics.iter().all(|diagnostic| {
                    !(diagnostic.category == Category::Spelling
                        && diagnostic.message.contains("not a recognised word"))
                }),
                "{text}: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn overlapping_distinct_diagnostics_are_preserved() {
        let text = "tiths is a typo-ridden sentcince with many errors. Also, did you know tht i have a laptop with a ryzen ai 9 hx 370 chip. it's decently cpool, and thats how this rproofreading software is working!!!!!! Wowee, what'a thing.";
        let diagnostics = lint(text, Language::EnGb);
        let i = diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "i")
            .expect("expected a diagnostic for 'i'");
        assert_eq!(i.category, Category::Capitalisation);
        assert_eq!(i.suggestions[0].replacement, "I");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                utf16_slice(text, diagnostic.start, diagnostic.end) == "sentcince"
                    && diagnostic.category == Category::Spelling
            }),
            "{diagnostics:?}"
        );
        assert!(
            diagnostics.iter().any(|diagnostic| {
                utf16_slice(text, diagnostic.start, diagnostic.end) == "tiths"
                    && diagnostic.category == Category::Spelling
                    && diagnostic.suggestions.is_empty()
            }),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn sample_text_produces_in_bounds_diagnostics() {
        let text = include_str!("../../../samples/sample1.txt");
        let diagnostics = lint(text, Language::EnGb);
        let utf16_len = text.encode_utf16().count();
        assert!(!diagnostics.is_empty());
        for diagnostic in diagnostics {
            assert!(diagnostic.start <= diagnostic.end);
            assert!(diagnostic.end <= utf16_len);
            assert!(!diagnostic.message.is_empty());
        }
    }
}
