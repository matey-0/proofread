use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use harper_core::linting::{Lint, LintGroup, LintKind, Linter, Suggestion};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::FstDictionary;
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
    harper_core::remove_overlaps(&mut lints);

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
