pub mod dictionary;
pub mod harper;
pub mod vale;

use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::settings::Settings;

const VALE_CONFIG: &str = "vale/default-uk.ini";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum DiagnosticSource {
    Harper,
    Vale,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Category {
    Grammar,
    Spelling,
    Punctuation,
    Capitalisation,
    Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum Severity {
    Suggestion,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DiagnosticSuggestion {
    pub label: String,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Diagnostic {
    pub source: DiagnosticSource,
    pub start: usize,
    pub end: usize,
    pub category: Category,
    pub message: String,
    pub suggestions: Vec<DiagnosticSuggestion>,
    pub severity: Severity,
    pub rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LintResult {
    pub diagnostics: Vec<Diagnostic>,
    pub vale_notice: Option<String>,
}

/// Run the enabled linters against `text`.
///
/// Harper and Vale are independent: a missing or failing Vale installation
/// produces a notice and never prevents Harper diagnostics from being
/// returned. All offsets in the result are UTF-16 code unit offsets.
pub fn lint_text(config_dir: &Path, text: &str, settings: &Settings) -> LintResult {
    let mut diagnostics = Vec::new();
    if settings.enable_harper {
        let custom_terms = dictionary::load_dictionary(config_dir).unwrap_or_default();
        diagnostics.extend(harper::lint_with_dictionary(text, &custom_terms));
    }

    let mut vale_notice = None;
    if settings.enable_vale {
        match vale::lint(
            config_dir,
            text,
            VALE_CONFIG,
            settings.vale_path.as_deref(),
        ) {
            Ok(vale_diagnostics) => diagnostics.extend(vale_diagnostics),
            Err(notice) => vale_notice = Some(notice),
        }
    }

    diagnostics.sort_by_key(|diagnostic| (diagnostic.start, diagnostic.end));
    LintResult {
        diagnostics,
        vale_notice,
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    fn utf16_slice(text: &str, start: usize, end: usize) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[start..end]).unwrap()
    }

    #[test]
    fn disabled_linters_return_nothing() {
        let dir = test_temp_dir("lint-disabled");
        let mut settings = Settings::default();
        settings.enable_harper = false;
        settings.enable_vale = false;

        let result = lint_text(&dir, "This is an test.", &settings);
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.vale_notice, None);
    }

    #[test]
    fn harper_runs_without_vale_and_offsets_are_utf16() {
        let dir = test_temp_dir("lint-harper-only");
        let mut settings = Settings::default();
        settings.enable_vale = false;

        let text = "😀 This is teh best.";
        let result = lint_text(&dir, text, &settings);
        assert_eq!(result.vale_notice, None);
        assert!(!result.diagnostics.is_empty());
        assert!(
            result
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.source == DiagnosticSource::Harper)
        );

        let typo = result
            .diagnostics
            .iter()
            .find(|diagnostic| utf16_slice(text, diagnostic.start, diagnostic.end) == "teh")
            .expect("Harper should flag 'teh'");
        assert_eq!(typo.category, Category::Spelling);
        assert_eq!(typo.start, 11);
        assert_eq!(typo.end, 14);
        assert!(!typo.message.is_empty());
    }

    #[test]
    fn harper_toggle_controls_harper_diagnostics() {
        let dir = test_temp_dir("lint-harper-toggle");
        let text = "The colour is nice.";
        let mut settings = Settings::default();
        settings.enable_vale = false;

        let on = lint_text(&dir, text, &settings);
        assert!(
            on.diagnostics.iter().all(|diagnostic| {
                utf16_slice(text, diagnostic.start, diagnostic.end) != "colour"
            })
        );

        settings.enable_harper = false;
        let off = lint_text(&dir, text, &settings);
        assert!(off.diagnostics.is_empty());
    }

    #[test]
    fn vale_toggle_controls_vale_notice() {
        let dir = test_temp_dir("lint-vale-toggle");
        let mut settings = Settings::default();
        settings.enable_vale = false;
        settings.vale_path = Some("/definitely/not/a/real/vale-binary".to_owned());
        let result = lint_text(&dir, "This is teh best.", &settings);
        assert_eq!(result.vale_notice, None);
        assert!(!result.diagnostics.is_empty());
    }

    #[test]
    fn missing_vale_is_a_notice_not_a_failure() {
        let dir = test_temp_dir("lint-vale-missing");
        let mut settings = Settings::default();
        settings.vale_path = Some("/definitely/not/a/real/vale-binary".to_owned());

        let text = "This is teh best.";
        let result = lint_text(&dir, text, &settings);
        let notice = result
            .vale_notice
            .expect("missing Vale should produce a notice");
        assert!(notice.contains("Vale"), "{notice}");
        assert!(
            result
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.source == DiagnosticSource::Harper)
        );
        assert!(!result.diagnostics.is_empty());
    }
}
