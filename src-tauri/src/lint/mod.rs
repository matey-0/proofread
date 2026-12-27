pub mod harper;
pub mod vale;

use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::presets::Preset;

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
pub fn lint_text(
    config_dir: &Path,
    text: &str,
    preset: &Preset,
    vale_path: Option<&str>,
) -> LintResult {
    let mut diagnostics = Vec::new();
    if preset.enable_harper {
        diagnostics.extend(harper::lint(text, preset.language));
    }

    let mut vale_notice = None;
    if preset.enable_vale {
        match vale::lint(config_dir, text, &preset.vale_config, vale_path) {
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
    use crate::presets::Preset;
    use crate::test_temp_dir;

    fn utf16_slice(text: &str, start: usize, end: usize) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[start..end]).unwrap()
    }

    #[test]
    fn disabled_linters_return_nothing() {
        let dir = test_temp_dir("lint-disabled");
        let mut preset = Preset::default();
        preset.enable_harper = false;
        preset.enable_vale = false;

        let result = lint_text(&dir, "This is an test.", &preset, None);
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.vale_notice, None);
    }

    #[test]
    fn harper_runs_without_vale_and_offsets_are_utf16() {
        let dir = test_temp_dir("lint-harper-only");
        let mut preset = Preset::default();
        preset.enable_vale = false;

        let text = "😀 This is teh best.";
        let result = lint_text(&dir, text, &preset, None);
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
    fn preset_language_controls_harper_dialect() {
        let dir = test_temp_dir("lint-dialect");
        let text = "The colour is nice.";
        let mut preset = Preset::default();
        preset.enable_vale = false;

        let british = lint_text(&dir, text, &preset, None);
        assert!(
            british.diagnostics.iter().all(|diagnostic| {
                utf16_slice(text, diagnostic.start, diagnostic.end) != "colour"
            })
        );

        preset.language = crate::presets::Language::EnUs;
        let american = lint_text(&dir, text, &preset, None);
        assert!(american.diagnostics.iter().any(|diagnostic| {
            diagnostic.source == DiagnosticSource::Harper
                && utf16_slice(text, diagnostic.start, diagnostic.end) == "colour"
        }));

        preset.enable_harper = false;
        let harper_off = lint_text(&dir, text, &preset, None);
        assert!(harper_off.diagnostics.is_empty());
    }

    #[test]
    fn vale_toggle_controls_vale_notice() {
        let dir = test_temp_dir("lint-vale-toggle");
        let mut preset = Preset::default();
        preset.enable_vale = false;
        let result = lint_text(
            &dir,
            "This is teh best.",
            &preset,
            Some("/definitely/not/a/real/vale-binary"),
        );
        assert_eq!(result.vale_notice, None);
        assert!(!result.diagnostics.is_empty());
    }

    #[test]
    fn missing_vale_is_a_notice_not_a_failure() {
        let dir = test_temp_dir("lint-vale-missing");
        let mut preset = Preset::default();
        preset.enable_harper = true;
        preset.enable_vale = true;

        let text = "This is teh best.";
        let result = lint_text(
            &dir,
            text,
            &preset,
            Some("/definitely/not/a/real/vale-binary"),
        );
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
