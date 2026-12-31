pub mod dictionary;
pub mod harper;
pub mod languagetool;
pub mod vale;

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::settings::Settings;

const VALE_CONFIG: &str = "vale/default-uk.ini";
/// Timeout cap for live input-box lint checks (long enough for pasted essays
/// on local LanguageTool with n-grams, short enough to fail cleanly if down).
pub const LANGUAGETOOL_LIVE_TIMEOUT_SECS: u64 = 10;
/// Timeout cap for Stage A / Stage E proofread checks against local LanguageTool.
pub const LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS: u64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum DiagnosticSource {
    Harper,
    Vale,
    #[serde(rename = "languagetool")]
    #[ts(rename = "languagetool")]
    LanguageTool,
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
    #[serde(default)]
    pub languagetool_notice: Option<String>,
}

/// Run the local in-process/CLI linters (Harper + Vale) synchronously against `text`.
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
        languagetool_notice: None,
    }
}

/// Run all enabled linters against `text`, including the optional local
/// LanguageTool server when `settings.languagetool.enabled` is true.
/// Failures from LanguageTool surface as `languagetool_notice` and never block
/// Harper or Vale diagnostics.
pub async fn lint_text_async(config_dir: &Path, text: &str, settings: &Settings) -> LintResult {
    lint_text_async_with_timeout(
        config_dir,
        text,
        settings,
        LANGUAGETOOL_LIVE_TIMEOUT_SECS,
    )
    .await
}

/// Same as [`lint_text_async`], with an explicit LanguageTool timeout cap in
/// seconds (used by Stage A / Stage E proofread passes on long documents).
pub async fn lint_text_async_with_timeout(
    config_dir: &Path,
    text: &str,
    settings: &Settings,
    languagetool_timeout_cap_secs: u64,
) -> LintResult {
    let dir_owned = config_dir.to_path_buf();
    let text_owned = text.to_owned();
    let sync_settings = settings.clone();
    let local_future = tauri::async_runtime::spawn_blocking(move || {
        lint_text(&dir_owned, &text_owned, &sync_settings)
    });

    let lt_future = async {
        if !settings.languagetool.enabled {
            return Ok(Vec::new());
        }
        let dict = dictionary::load_dictionary(config_dir).unwrap_or_default();
        let timeout = Duration::from_secs(
            u64::from(settings.request_timeout_sec.max(1))
                .min(languagetool_timeout_cap_secs.max(1)),
        );
        languagetool::lint(&settings.languagetool.base_url, text, &dict, timeout).await
    };

    let (local_res, lt_res) = tokio::join!(local_future, lt_future);
    let mut result = local_res.unwrap_or(LintResult {
        diagnostics: Vec::new(),
        vale_notice: None,
        languagetool_notice: None,
    });
    match lt_res {
        Ok(lt_diags) => result.diagnostics.extend(lt_diags),
        Err(notice) => result.languagetool_notice = Some(notice),
    }
    result
        .diagnostics
        .sort_by_key(|diagnostic| (diagnostic.start, diagnostic.end));
    result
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
