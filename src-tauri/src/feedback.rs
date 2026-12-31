//! Optional local-only accept/reject/undo feedback log (`~/.config/proofread/feedback.jsonl`).
//!
//! Off by default (`settings.feedback_log_enabled == false`). Stores one JSON
//! object per line containing only the edited sentence pair, changed span,
//! categories, guard flags, action and model/prompt metadata — never raw full
//! documents.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::analysis::words::words;
use crate::diff::CorrectionSeverity;
use crate::lint::Category;

pub const FEEDBACK_LOG_FILE: &str = "feedback.jsonl";
pub const PROMPT_VERSION: &str = "stage4-principles-v1";

/// Recommended minimum number of resolved accept/reject decisions before
/// enabling voice-history personalisation in practice.
pub const VOICE_HISTORY_RECOMMENDED_MIN: usize = 300;

/// Default number of similar past decisions retrieved for one `d3:mini` check.
pub const DEFAULT_VOICE_HISTORY_EXAMPLES: usize = 4;

/// Minimum similarity score required before injecting a past decision as a
/// read-only example (prevents unrelated history from polluting `d3:mini`).
pub const MIN_RETRIEVAL_SIMILARITY: f64 = 0.12;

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

/// Load all valid entries from `feedback.jsonl` in chronological file order.
/// Returns an empty list if the file doesn't exist; malformed lines are skipped
/// so a partial write never breaks proofreading.
pub fn load_entries(config_dir: &Path) -> Result<Vec<FeedbackEntry>, String> {
    load_entries_from_path(&feedback_log_path(config_dir))
}

/// Load all valid entries from an explicit JSONL path in file order.
pub fn load_entries_from_path(path: &Path) -> Result<Vec<FeedbackEntry>, String> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("failed to read {}: {error}", path.display())),
    };
    let mut entries = Vec::new();
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<FeedbackEntry>(trimmed) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FeedbackKey {
    original_sentence: String,
    revised_sentence: String,
    orig_span: String,
    replacement_span: String,
}

fn entry_key(entry: &FeedbackEntry) -> FeedbackKey {
    FeedbackKey {
        original_sentence: entry.original_sentence.trim().to_lowercase(),
        revised_sentence: entry.revised_sentence.trim().to_lowercase(),
        orig_span: entry.orig_span.trim().to_lowercase(),
        replacement_span: entry.replacement_span.trim().to_lowercase(),
    }
}

/// Collapse repeated actions on the same edit down to each edit's latest
/// decision in chronological order, dropping entries whose latest action is
/// `Undo`.
pub fn resolve_final_decisions(entries: &[FeedbackEntry]) -> Vec<FeedbackEntry> {
    let mut latest_index: HashMap<FeedbackKey, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        latest_index.insert(entry_key(entry), index);
    }
    let mut resolved = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if latest_index.get(&entry_key(entry)) == Some(&index)
            && entry.action != FeedbackAction::Undo
        {
            resolved.push(entry.clone());
        }
    }
    resolved
}

/// Split resolved decisions chronologically into `(history_train, holdout_test)`
/// where `holdout_test` is the most recent `holdout_fraction` (e.g. `0.20`).
pub fn chronological_holdout_split(
    resolved: &[FeedbackEntry],
    holdout_fraction: f64,
) -> (&[FeedbackEntry], &[FeedbackEntry]) {
    if resolved.len() < 2 {
        return (resolved, &[]);
    }
    let frac = holdout_fraction.clamp(0.0, 0.5);
    let holdout = ((resolved.len() as f64) * frac).round() as usize;
    let holdout = holdout.clamp(1, resolved.len() - 1);
    let split = resolved.len() - holdout;
    (&resolved[..split], &resolved[split..])
}

/// Query describing the current candidate edit for local voice-history
/// retrieval.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceHistoryQuery {
    pub original_sentence: String,
    pub revised_sentence: String,
    pub orig_span: String,
    pub replacement_span: String,
    pub categories: Vec<Category>,
    pub protected: bool,
    pub guard_rejected: bool,
    pub optional: bool,
}

/// Read-only past choice formatted for `d3:mini`'s System One state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceHistoryExample {
    /// `"accepted"` or `"rejected"`.
    pub author_choice: String,
    pub original_sentence: String,
    pub revised_sentence: String,
    pub orig_span: String,
    pub replacement_span: String,
    pub categories: Vec<Category>,
}

fn normalise_text_tokens(text: &str) -> Vec<String> {
    words(text)
        .into_iter()
        .map(|w| w.text.to_lowercase().replace(['’', '‘'], "'"))
        .filter(|w| !w.is_empty())
        .collect()
}

fn token_ngrams(text: &str) -> HashSet<String> {
    let tokens = normalise_text_tokens(text);
    let mut set = HashSet::with_capacity(tokens.len() * 2);
    for token in &tokens {
        set.insert(token.clone());
    }
    for pair in tokens.windows(2) {
        set.insert(format!("{} {}", pair[0], pair[1]));
    }
    set
}

fn span_features(orig_span: &str, replacement_span: &str) -> HashSet<String> {
    let mut set = HashSet::new();
    for (prefix, raw) in [("o:", orig_span), ("r:", replacement_span)] {
        let lower = raw.trim().to_lowercase().replace(['’', '‘'], "'");
        for tok in normalise_text_tokens(&lower) {
            set.insert(format!("{prefix}{tok}"));
            set.insert(format!("w:{tok}"));
        }
        let chars: Vec<char> = lower.chars().collect();
        if chars.len() >= 3 {
            for tri in chars.windows(3) {
                let gram: String = tri.iter().collect();
                set.insert(format!("{prefix}3:{gram}"));
            }
        } else if !lower.is_empty() {
            set.insert(format!("{prefix}raw:{lower}"));
        }
    }
    set
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.len() + b.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditShape {
    Deletion,
    Insertion,
    Shortening,
    Expansion,
    SameLengthSwap,
}

fn edit_shape(orig_span: &str, replacement_span: &str) -> EditShape {
    let orig_w = normalise_text_tokens(orig_span).len();
    let repl_w = normalise_text_tokens(replacement_span).len();
    if orig_w > 0 && repl_w == 0 {
        EditShape::Deletion
    } else if orig_w == 0 && repl_w > 0 {
        EditShape::Insertion
    } else if orig_w > repl_w {
        EditShape::Shortening
    } else if repl_w > orig_w {
        EditShape::Expansion
    } else {
        EditShape::SameLengthSwap
    }
}

fn category_overlap(a: &[Category], b: &[Category]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let set_a: HashSet<Category> = a.iter().copied().collect();
    let set_b: HashSet<Category> = b.iter().copied().collect();
    let inter = set_a.intersection(&set_b).count();
    let union = set_a.len() + set_b.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// Pure-Rust similarity score in `0.0..=1.0` between a candidate edit query
/// and a past resolved feedback entry.
pub fn feedback_similarity(query: &VoiceHistoryQuery, entry: &FeedbackEntry) -> f64 {
    let q_span = span_features(&query.orig_span, &query.replacement_span);
    let e_span = span_features(&entry.orig_span, &entry.replacement_span);
    let span_sim = jaccard(&q_span, &e_span);

    let q_sent = token_ngrams(&format!(
        "{} {}",
        query.original_sentence, query.revised_sentence
    ));
    let e_sent = token_ngrams(&format!(
        "{} {}",
        entry.original_sentence, entry.revised_sentence
    ));
    let sent_sim = jaccard(&q_sent, &e_sent);

    let shape_sim = if edit_shape(&query.orig_span, &query.replacement_span)
        == edit_shape(&entry.orig_span, &entry.replacement_span)
    {
        1.0
    } else {
        0.0
    };

    let cat_sim = category_overlap(&query.categories, &entry.categories);
    let mut flag_matches = 0.0;
    let mut flag_total = 0.0;
    for (q_flag, e_flag) in [
        (query.protected, entry.protected),
        (query.guard_rejected, entry.guard_rejected),
        (query.optional, entry.optional),
    ] {
        if q_flag || e_flag {
            flag_total += 1.0;
            if q_flag == e_flag {
                flag_matches += 1.0;
            }
        }
    }
    let meta_sim = if flag_total > 0.0 {
        0.65 * cat_sim + 0.35 * (flag_matches / flag_total)
    } else {
        cat_sim
    };

    // Weighted combination: lexical/n-gram span match dominates, followed by
    // sentence context, category/guard metadata, and edit shape.
    0.45 * span_sim + 0.25 * sent_sim + 0.20 * meta_sim + 0.10 * shape_sim
}

/// Retrieve up to `limit` most similar past accept/reject decisions from
/// `resolved_history` (already deduplicated with `resolve_final_decisions`).
///
/// Exact matches of the query sentence pair itself are skipped to prevent
/// self-leakage, and candidates below `MIN_RETRIEVAL_SIMILARITY` are dropped.
pub fn retrieve_similar_examples(
    query: &VoiceHistoryQuery,
    resolved_history: &[FeedbackEntry],
    limit: usize,
) -> Vec<VoiceHistoryExample> {
    if limit == 0 || resolved_history.is_empty() {
        return Vec::new();
    }
    let q_orig_norm = query.original_sentence.trim().to_lowercase();
    let q_rev_norm = query.revised_sentence.trim().to_lowercase();

    let mut scored: Vec<(f64, usize, &FeedbackEntry)> = resolved_history
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.action != FeedbackAction::Undo
                && !(entry.original_sentence.trim().to_lowercase() == q_orig_norm
                    && entry.revised_sentence.trim().to_lowercase() == q_rev_norm)
        })
        .filter_map(|(index, entry)| {
            let score = feedback_similarity(query, entry);
            (score >= MIN_RETRIEVAL_SIMILARITY).then_some((score, index, entry))
        })
        .collect();

    // Highest similarity first; break ties in favour of the most recent decision.
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
    });

    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, entry)| VoiceHistoryExample {
            author_choice: match entry.action {
                FeedbackAction::Accept => "accepted".to_owned(),
                FeedbackAction::Reject => "rejected".to_owned(),
                FeedbackAction::Undo => "undone".to_owned(),
            },
            original_sentence: entry.original_sentence.clone(),
            revised_sentence: entry.revised_sentence.clone(),
            orig_span: entry.orig_span.clone(),
            replacement_span: entry.replacement_span.clone(),
            categories: entry.categories.clone(),
        })
        .collect()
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

    fn make_entry(
        action: FeedbackAction,
        orig_s: &str,
        rev_s: &str,
        orig_span: &str,
        repl_span: &str,
        cat: Category,
    ) -> FeedbackEntry {
        FeedbackEntry {
            timestamp: "2026-12-31T00:00:00Z".to_owned(),
            action,
            original_sentence: orig_s.to_owned(),
            revised_sentence: rev_s.to_owned(),
            orig_span: orig_span.to_owned(),
            replacement_span: repl_span.to_owned(),
            categories: vec![cat],
            severity: CorrectionSeverity::Low,
            optional: false,
            protected: false,
            protected_reason: None,
            guard_rejected: false,
            warnings: Vec::new(),
            provider: "mock".to_owned(),
            model: "gemma".to_owned(),
            prompt_version: PROMPT_VERSION.to_owned(),
        }
    }

    #[test]
    fn resolve_final_decisions_keeps_latest_non_undo_in_chronological_order() {
        let entries = vec![
            make_entry(
                FeedbackAction::Accept,
                "First sentence.",
                "First sentence!",
                ".",
                "!",
                Category::Punctuation,
            ),
            make_entry(
                FeedbackAction::Accept,
                "Second sentence.",
                "Second revised.",
                "sentence",
                "revised",
                Category::Style,
            ),
            make_entry(
                FeedbackAction::Undo,
                "Second sentence.",
                "Second revised.",
                "sentence",
                "revised",
                Category::Style,
            ),
            make_entry(
                FeedbackAction::Reject,
                "First sentence.",
                "First sentence!",
                ".",
                "!",
                Category::Punctuation,
            ),
        ];
        let resolved = resolve_final_decisions(&entries);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].original_sentence, "First sentence.");
        assert_eq!(resolved[0].action, FeedbackAction::Reject);
    }

    #[test]
    fn retrieve_similar_examples_ranks_lexical_and_category_matches_and_skips_exact_self() {
        let history = vec![
            make_entry(
                FeedbackAction::Reject,
                "That fucking meeting dragged on for hours.",
                "That dreadful meeting dragged on for hours.",
                "fucking",
                "dreadful",
                Category::Style,
            ),
            make_entry(
                FeedbackAction::Reject,
                "The whole fucking plan fell apart.",
                "The whole terrible plan fell apart.",
                "fucking",
                "terrible",
                Category::Style,
            ),
            make_entry(
                FeedbackAction::Accept,
                "We will meat at noon.",
                "We will meet at noon.",
                "meat",
                "meet",
                Category::Spelling,
            ),
        ];
        let query = VoiceHistoryQuery {
            original_sentence: "This fucking script broke again.".to_owned(),
            revised_sentence: "This frustrating script broke again.".to_owned(),
            orig_span: "fucking".to_owned(),
            replacement_span: "frustrating".to_owned(),
            categories: vec![Category::Style],
            ..VoiceHistoryQuery::default()
        };
        let retrieved = retrieve_similar_examples(&query, &history, 3);
        assert!(retrieved.len() >= 2, "{retrieved:?}");
        assert_eq!(retrieved[0].author_choice, "rejected");
        assert_eq!(retrieved[0].orig_span, "fucking");
        assert_eq!(retrieved[1].author_choice, "rejected");
        assert_eq!(retrieved[1].orig_span, "fucking");

        // Exact self-match is excluded to avoid leakage.
        let self_query = VoiceHistoryQuery {
            original_sentence: history[0].original_sentence.clone(),
            revised_sentence: history[0].revised_sentence.clone(),
            orig_span: history[0].orig_span.clone(),
            replacement_span: history[0].replacement_span.clone(),
            categories: vec![Category::Style],
            ..VoiceHistoryQuery::default()
        };
        let self_retrieved = retrieve_similar_examples(&self_query, &history, 3);
        assert!(
            self_retrieved
                .iter()
                .all(|ex| ex.original_sentence != history[0].original_sentence)
        );
    }

    #[test]
    fn chronological_holdout_split_reserves_most_recent_twenty_percent() {
        let entries: Vec<FeedbackEntry> = (0..10)
            .map(|i| {
                make_entry(
                    FeedbackAction::Accept,
                    &format!("Orig {i}."),
                    &format!("Rev {i}."),
                    "a",
                    "b",
                    Category::Style,
                )
            })
            .collect();
        let (train, test) = chronological_holdout_split(&entries, 0.20);
        assert_eq!(train.len(), 8);
        assert_eq!(test.len(), 2);
        assert_eq!(train[0].original_sentence, "Orig 0.");
        assert_eq!(test[0].original_sentence, "Orig 8.");
        assert_eq!(test[1].original_sentence, "Orig 9.");
    }
}
