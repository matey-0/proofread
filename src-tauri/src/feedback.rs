//! Optional local-only accept/reject/undo feedback log (`~/.config/proofread/feedback.jsonl`).
//!
//! Off by default (`settings.feedback_log_enabled == false`). Stores one JSON
//! object per line containing only the edited sentence pair, changed span,
//! categories, guard flags, action and model/prompt metadata — never raw full
//! documents.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::diff::CorrectionSeverity;
use crate::lint::Category;

pub const FEEDBACK_LOG_FILE: &str = "feedback.jsonl";
pub const PROMPT_VERSION: &str = "stage4-principles-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum FeedbackAction {
    Accept,
    Reject,
    Undo,
}

/// Payload sent from the UI when the user accepts, rejects or undoes an edit
/// while feedback logging is enabled. Never carries a raw full document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct FeedbackEntryInput {
    pub action: FeedbackAction,
    pub original_sentence: String,
    pub revised_sentence: String,
    pub orig_span: String,
    pub replacement_span: String,
    pub categories: Vec<Category>,
    pub severity: CorrectionSeverity,
    pub optional: bool,
    pub protected: bool,
    pub protected_reason: Option<String>,
    pub guard_rejected: bool,
    pub warnings: Vec<String>,
    pub provider: String,
    pub model: String,
}

/// One persisted JSONL line in `~/.config/proofread/feedback.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackEntry {
    pub timestamp: String,
    pub action: FeedbackAction,
    pub original_sentence: String,
    pub revised_sentence: String,
    pub orig_span: String,
    pub replacement_span: String,
    pub categories: Vec<Category>,
    pub severity: CorrectionSeverity,
    pub optional: bool,
    pub protected: bool,
    pub protected_reason: Option<String>,
    pub guard_rejected: bool,
    pub warnings: Vec<String>,
    pub provider: String,
    pub model: String,
    pub prompt_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct FeedbackLogStatus {
    pub count: usize,
    pub path: String,
}

pub fn feedback_log_path(config_dir: &Path) -> PathBuf {
    config_dir.join(FEEDBACK_LOG_FILE)
}

/// Convert Unix seconds to an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`)
/// using Howard Hinnant's civil-from-days algorithm, avoiding external date crates.
pub fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn now_utc_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_unix_utc(secs)
}

/// Append one feedback entry to `config_dir/feedback.jsonl`.
pub fn append_entry(config_dir: &Path, input: FeedbackEntryInput) -> Result<(), String> {
    fs::create_dir_all(config_dir)
        .map_err(|error| format!("failed to create {}: {error}", config_dir.display()))?;
    let path = feedback_log_path(config_dir);
    let entry = FeedbackEntry {
        timestamp: now_utc_iso8601(),
        action: input.action,
        original_sentence: input.original_sentence,
        revised_sentence: input.revised_sentence,
        orig_span: input.orig_span,
        replacement_span: input.replacement_span,
        categories: input.categories,
        severity: input.severity,
        optional: input.optional,
        protected: input.protected,
        protected_reason: input.protected_reason,
        guard_rejected: input.guard_rejected,
        warnings: input.warnings,
        provider: input.provider,
        model: input.model,
        prompt_version: PROMPT_VERSION.to_owned(),
    };
    let line = serde_json::to_string(&entry)
        .map_err(|error| format!("failed to serialise feedback entry: {error}"))?;

    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(|error| format!("failed to open {}: {error}", path.display()))?;
    writeln!(file, "{line}")
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Return how many entries are currently stored in `feedback.jsonl` and its path.
pub fn status(config_dir: &Path) -> Result<FeedbackLogStatus, String> {
    let path = feedback_log_path(config_dir);
    let count = match fs::read_to_string(&path) {
        Ok(contents) => contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(format!("failed to read {}: {error}", path.display())),
    };
    Ok(FeedbackLogStatus {
        count,
        path: path.display().to_string(),
    })
}

/// Delete `feedback.jsonl` if present. Succeeds cleanly when already absent.
pub fn delete_log(config_dir: &Path) -> Result<(), String> {
    let path = feedback_log_path(config_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("failed to delete {}: {error}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    #[test]
    fn utc_timestamp_formatting_matches_known_dates() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_709_164_865), "2024-02-29T00:01:05Z");
    }

    #[test]
    fn append_status_and_delete_roundtrip() {
        let dir = test_temp_dir("feedback-roundtrip");
        assert_eq!(status(&dir).unwrap().count, 0);

        append_entry(
            &dir,
            FeedbackEntryInput {
                action: FeedbackAction::Reject,
                original_sentence: "She wrote, “The color was gray.”".to_owned(),
                revised_sentence: "She wrote, “The colour was grey.”".to_owned(),
                orig_span: "color".to_owned(),
                replacement_span: "colour".to_owned(),
                categories: vec![Category::Spelling],
                severity: CorrectionSeverity::Medium,
                optional: false,
                protected: true,
                protected_reason: Some("Inside a direct quotation".to_owned()),
                guard_rejected: false,
                warnings: Vec::new(),
                provider: "fastflowlm".to_owned(),
                model: "gemma4-it:26b-a4b".to_owned(),
            },
        )
        .unwrap();

        assert_eq!(status(&dir).unwrap().count, 1);
        let raw = fs::read_to_string(feedback_log_path(&dir)).unwrap();
        let entry: FeedbackEntry = serde_json::from_str(raw.trim()).unwrap();
        assert_eq!(entry.action, FeedbackAction::Reject);
        assert_eq!(entry.prompt_version, PROMPT_VERSION);
        assert!(entry.protected);
        assert!(entry.timestamp.ends_with('Z'));

        delete_log(&dir).unwrap();
        assert_eq!(status(&dir).unwrap().count, 0);
        // Deleting again when already missing is a clean no-op.
        delete_log(&dir).unwrap();
    }
}
