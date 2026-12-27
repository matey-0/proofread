//! Optional decision-model check for LLM corrections.
//!
//! After the diff is shown in Best mode, up to [`MAX_DECISION_CHECKS`] eligible
//! corrections are sent to the shared System One decision endpoint for the
//! correction level's question. Changes in excluded categories, case,
//! punctuation, whitespace or typography-only edits, Harper spelling/grammar
//! fixes and small single-word typo fixes are never sent.

use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::analysis::stats::sentence_spans;
use crate::diff::{self, Correction, DiffResult};
use crate::lint::{Category, Diagnostic};
use crate::offsets::utf16_to_byte;
use crate::presets::CorrectionLevel;
use crate::settings::Provider;

use super::client::{self, CancellationToken};
use super::json;
use super::prompts::{self, DecisionPromptItem};

/// Maximum number of corrections checked in one proofread run.
pub const MAX_DECISION_CHECKS: usize = 40;

/// Light and Standard mark a correction optional below this probability.
pub const REJECT_BELOW_THRESHOLD: f64 = 0.35;

/// Comprehensive marks a correction optional above this probability.
pub const REJECT_ABOVE_THRESHOLD: f64 = 0.65;

/// Plain-language failure reasons, derived from HTTP status and error text
/// rather than from the provider's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionFailure {
    InvalidConfig,
    Unreachable,
    NoEndpoint,
    UnknownOrNonDecisionModel,
    Timeout,
    ServerError,
}

impl DecisionFailure {
    pub fn explanation(self) -> &'static str {
        match self {
            Self::InvalidConfig => "Check the provider's base URL and credentials.",
            Self::Unreachable => "Could not reach the server — is it running?",
            Self::NoEndpoint => "This server has no /v1/systemone endpoint.",
            Self::UnknownOrNonDecisionModel => "The model is unknown or not a decision model.",
            Self::Timeout => "The server did not answer in time.",
            Self::ServerError => "The server returned an error.",
        }
    }
}

pub fn classify_decision_failure(message: &str) -> DecisionFailure {
    let lower = message.to_ascii_lowercase();
    let code = message
        .strip_prefix("HTTP ")
        .and_then(|rest| rest.split_once(':'))
        .and_then(|(code, _)| code.trim().parse::<u16>().ok());
    let mentions_model = lower.contains("model") || lower.contains("runner");
    let model_rejected = lower.contains("not found")
        || lower.contains("does not exist")
        || lower.contains("no such model")
        || lower.contains("unknown model")
        || lower.contains("unsupported")
        || lower.contains("not supported")
        || lower.contains("does not support")
        || lower.contains("not a decision")
        || lower.contains("not installed")
        || lower.contains("is unavailable")
        || lower.contains("pull it first")
        || lower.contains("invalid model");

    if matches!(code, Some(404 | 405 | 501)) {
        if code == Some(404) && mentions_model && model_rejected {
            return DecisionFailure::UnknownOrNonDecisionModel;
        }
        return DecisionFailure::NoEndpoint;
    }
    if matches!(code, Some(400 | 422)) && mentions_model && model_rejected {
        return DecisionFailure::UnknownOrNonDecisionModel;
    }
    if mentions_model && model_rejected {
        return DecisionFailure::UnknownOrNonDecisionModel;
    }
    if lower.contains("/v1/systemone") || lower.contains("/v1/decisions") {
        return DecisionFailure::NoEndpoint;
    }
    DecisionFailure::ServerError
}

pub fn classify_decision_error(error: &client::LlmError) -> DecisionFailure {
    match error {
        client::LlmError::InvalidConfig(_) => DecisionFailure::InvalidConfig,
        client::LlmError::Unreachable(_) => DecisionFailure::Unreachable,
        client::LlmError::ModelNotFound(_) => DecisionFailure::UnknownOrNonDecisionModel,
        client::LlmError::Timeout(_) => DecisionFailure::Timeout,
        client::LlmError::Server(message) | client::LlmError::Malformed(message) => {
            classify_decision_failure(message)
        }
        client::LlmError::EmptyOutput
        | client::LlmError::Truncated
        | client::LlmError::Cancelled => DecisionFailure::ServerError,
    }
}

fn decision_error_message(error: &client::LlmError) -> String {
    match error {
        client::LlmError::Server(message) | client::LlmError::Malformed(message) => {
            server_error_message(message)
        }
        other => other.to_string(),
    }
}

fn server_error_message(message: &str) -> String {
    message
        .strip_prefix("the decision server reported an error: ")
        .unwrap_or(message)
        .to_owned()
}

fn elapsed_ms(started: Instant) -> u32 {
    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}

/// Return the model name reported by the server when present, otherwise the
/// configured name. This is display-only and is never compared to the typed
/// name, since some servers (e.g. FastFlowLM d1) omit `model` in the reply.
fn reported_model(raw: &str, fallback: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| fallback.to_owned())
}

/// Result of the Settings Test button. `message` carries the server's own
/// error text on failure, alongside a plain `explanation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DecisionTestResult {
    pub ok: bool,
    pub model: Option<String>,
    pub elapsed_ms: Option<u32>,
    pub explanation: Option<String>,
    pub message: Option<String>,
}

/// Verify a System One endpoint with one tiny yes/no request using the values
/// currently shown in Settings, whether or not they have been saved.
pub async fn probe_endpoint(
    provider: &Provider,
    model: &str,
    timeout: Duration,
    cancel: &CancellationToken,
) -> DecisionTestResult {
    let started = Instant::now();
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return DecisionTestResult {
            ok: false,
            model: None,
            elapsed_ms: None,
            explanation: Some("Enter a model name to test.".to_owned()),
            message: None,
        };
    }
    let questions = prompts::build_probe_questions();
    let response = client::decision(
        provider,
        trimmed,
        prompts::PROBE_STATE,
        questions,
        timeout,
        cancel,
    )
    .await;
    let parsed = match response {
        Ok(raw) => json::parse_decision_answers(&raw, &[prompts::PROBE_QUESTION_ID])
            .map(|_| reported_model(&raw, trimmed))
            .map_err(|message| {
                (
                    classify_decision_failure(&message),
                    server_error_message(&message),
                )
            }),
        Err(error) => Err((
            classify_decision_error(&error),
            decision_error_message(&error),
        )),
    };
    match parsed {
        Ok(model) => DecisionTestResult {
            ok: true,
            model: Some(model),
            elapsed_ms: Some(elapsed_ms(started)),
            explanation: None,
            message: None,
        },
        Err((kind, message)) => DecisionTestResult {
            ok: false,
            model: None,
            elapsed_ms: Some(elapsed_ms(started)),
            explanation: Some(kind.explanation().to_owned()),
            message: Some(message),
        },
    }
}

/// Detailed outcome of a proofread's optional decision check, including how
/// many changes were checked for the status bar.
#[derive(Debug, Clone)]
pub struct DecisionCheckOutcome {
    pub checked: u32,
    pub updated: DiffResult,
}

#[derive(Debug, Clone)]
pub struct DecisionCheckFailure {
    pub checked: u32,
    pub explanation: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    Deletion,
    Insertion,
    Replacement,
}

impl ChangeKind {
    fn priority(self) -> u8 {
        match self {
            Self::Deletion => 0,
            Self::Insertion => 1,
            Self::Replacement => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DecisionCandidate {
    index: usize,
    kind: ChangeKind,
    span_words: usize,
}

fn overlapping_sentence_range(
    original: &str,
    correction: &Correction,
    sentences: &[Range<usize>],
) -> Range<usize> {
    if sentences.is_empty() {
        return 0..original.len();
    }
    let start = utf16_to_byte(original, correction.orig_start);
    let end = utf16_to_byte(original, correction.orig_end);
    let mut first: Option<usize> = None;
    let mut last: Option<usize> = None;
    for span in sentences {
        let overlaps = if start == end {
            span.start <= start && start < span.end
        } else {
            span.start < end && start < span.end
        };
        if overlaps {
            if first.is_none() {
                first = Some(span.start);
            }
            last = Some(span.end);
        }
    }
    if let (Some(start), Some(end)) = (first, last) {
        return start..end;
    }
    if let Some(span) = sentences
        .iter()
        .find(|span| span.start <= start && start <= span.end)
    {
        return span.clone();
    }
    if let Some(span) = sentences.iter().rev().find(|span| span.end <= start) {
        return span.clone();
    }
    sentences.first().cloned().unwrap_or(0..original.len())
}

fn rewrite_sentence(original: &str, range: &Range<usize>, corrections: &[Correction]) -> String {
    let mut output = String::new();
    let mut cursor = range.start;
    for correction in corrections {
        if correction.needs_review {
            continue;
        }
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        let applies = if start == end {
            range.start <= start && start <= range.end
        } else {
            start < range.end && end > range.start
        };
        if !applies {
            continue;
        }
        let replace_start = start.max(range.start).max(cursor);
        let replace_end = end.min(range.end);
        if replace_start < cursor || replace_end < replace_start {
            continue;
        }
        output.push_str(&original[cursor..replace_start]);
        output.push_str(&correction.replacement);
        cursor = replace_end;
    }
    if cursor <= range.end {
        output.push_str(&original[cursor..range.end]);
    }
    output
}

fn classify_change(orig: &str, replacement: &str) -> Option<(ChangeKind, usize)> {
    let old_words = diff::count_words(orig);
    let new_words = diff::count_words(replacement);
    if old_words == 0 && new_words == 0 {
        return None;
    }
    let kind = if old_words > 0 && new_words == 0 {
        ChangeKind::Deletion
    } else if old_words == 0 && new_words > 0 {
        ChangeKind::Insertion
    } else {
        ChangeKind::Replacement
    };
    Some((kind, old_words.max(new_words)))
}

fn level_allows(level: CorrectionLevel, kind: ChangeKind, span_words: usize) -> bool {
    match level {
        CorrectionLevel::Light => true,
        CorrectionLevel::Standard => kind == ChangeKind::Deletion || span_words >= 3,
        CorrectionLevel::Comprehensive => span_words >= 6,
    }
}

fn candidate_for(
    index: usize,
    correction: &Correction,
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
) -> Option<DecisionCandidate> {
    if correction.needs_review {
        return None;
    }
    if matches!(
        correction.category,
        Category::Capitalisation | Category::Punctuation
    ) {
        return None;
    }
    if diff::backed_by_harper_spelling_or_grammar(correction, diagnostics) {
        return None;
    }
    if diff::differs_only_in_whitespace_or_typography(&correction.orig, &correction.replacement)
        || diff::differs_only_in_case_punctuation_whitespace_or_typography(
            &correction.orig,
            &correction.replacement,
        )
    {
        return None;
    }
    if diff::is_single_word_typo_fix(&correction.orig, &correction.replacement) {
        return None;
    }
    let (kind, span_words) = classify_change(&correction.orig, &correction.replacement)?;
    if !level_allows(level, kind, span_words) {
        return None;
    }
    Some(DecisionCandidate {
        index,
        kind,
        span_words,
    })
}

/// Indices into `corrections` selected for the decision check, in priority
/// order: deletions, then insertions, then the longest changes. At most
/// [`MAX_DECISION_CHECKS`] indices are returned.
pub fn select_decision_indices(
    corrections: &[Correction],
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
) -> Vec<usize> {
    let mut candidates: Vec<DecisionCandidate> = corrections
        .iter()
        .enumerate()
        .filter_map(|(index, correction)| candidate_for(index, correction, diagnostics, level))
        .collect();
    candidates.sort_by(|a, b| {
        a.kind
            .priority()
            .cmp(&b.kind.priority())
            .then_with(|| b.span_words.cmp(&a.span_words))
            .then_with(|| a.index.cmp(&b.index))
    });
    candidates.truncate(MAX_DECISION_CHECKS);
    candidates
        .into_iter()
        .map(|candidate| candidate.index)
        .collect()
}

fn prompt_item_for(
    original: &str,
    sentences: &[Range<usize>],
    corrections: &[Correction],
    correction: &Correction,
) -> DecisionPromptItem {
    let range = overlapping_sentence_range(original, correction, sentences);
    let original_sentence = original
        .get(range.clone())
        .unwrap_or_default()
        .trim()
        .to_owned();
    let changed_sentence = rewrite_sentence(original, &range, corrections)
        .trim()
        .to_owned();
    DecisionPromptItem {
        id: correction.id.clone(),
        original_sentence,
        changed_sentence,
    }
}

/// Build the sentence-context items for the selected corrections, in priority
/// order.
pub fn build_decision_items(
    original: &str,
    corrections: &[Correction],
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
) -> Vec<DecisionPromptItem> {
    let sentences = sentence_spans(original);
    select_decision_indices(corrections, diagnostics, level)
        .into_iter()
        .filter_map(|index| {
            let correction = &corrections[index];
            let item = prompt_item_for(original, &sentences, corrections, correction);
            (!item.original_sentence.is_empty() || !item.changed_sentence.is_empty())
                .then_some(item)
        })
        .collect()
}

/// Whether a decided probability should mark the correction optional and
/// rejected for the given correction level.
pub fn should_mark_optional(level: CorrectionLevel, score: f64) -> bool {
    match level {
        CorrectionLevel::Light | CorrectionLevel::Standard => score < REJECT_BELOW_THRESHOLD,
        CorrectionLevel::Comprehensive => score > REJECT_ABOVE_THRESHOLD,
    }
}

/// Mark corrections whose score fails the level's policy as optional.
pub fn apply_decision_answers(
    corrections: &mut [Correction],
    answers: &HashMap<String, f64>,
    level: CorrectionLevel,
) {
    for correction in corrections {
        if answers
            .get(&correction.id)
            .is_some_and(|score| should_mark_optional(level, *score))
        {
            correction.optional = true;
        }
    }
}

/// Ask the configured decision model about every selected correction and
/// return an updated diff plus the number of changes checked. Failures return
/// an error so the caller can leave the original corrections unchanged.
/// `on_progress(completed, total)` is called at the start and after each
/// individual check.
#[allow(clippy::too_many_arguments)]
pub async fn check_optional_corrections_detailed<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    let selected = select_decision_indices(&diff_result.corrections, diagnostics, level);
    if selected.is_empty() {
        return Ok(DecisionCheckOutcome {
            checked: 0,
            updated: diff_result.clone(),
        });
    }
    let sentences = sentence_spans(original);
    let items: Vec<(usize, DecisionPromptItem)> = selected
        .into_iter()
        .filter_map(|index| {
            let correction = &diff_result.corrections[index];
            let item = prompt_item_for(original, &sentences, &diff_result.corrections, correction);
            (!item.original_sentence.is_empty() || !item.changed_sentence.is_empty())
                .then_some((index, item))
        })
        .collect();
    if items.is_empty() {
        return Ok(DecisionCheckOutcome {
            checked: 0,
            updated: diff_result.clone(),
        });
    }

    let total = items.len() as u32;
    on_progress(0, total);
    let mut answers = HashMap::with_capacity(items.len());
    for (position, (_, item)) in items.iter().enumerate() {
        let checked = position as u32;
        if cancel.is_cancelled() {
            return Err(DecisionCheckFailure {
                checked,
                explanation: "Cancelled.".to_owned(),
                message: String::new(),
            });
        }
        let state = prompts::build_decision_state(std::slice::from_ref(item));
        let questions = prompts::build_decision_questions(std::slice::from_ref(item), level);
        let raw = client::decision(provider, model, &state, questions, timeout, cancel)
            .await
            .map_err(|error| DecisionCheckFailure {
                checked,
                explanation: classify_decision_error(&error).explanation().to_owned(),
                message: decision_error_message(&error),
            })?;
        let expected = [item.id.as_str()];
        let parsed = json::parse_decision_answers(&raw, &expected).map_err(|message| {
            DecisionCheckFailure {
                checked,
                explanation: classify_decision_failure(&message).explanation().to_owned(),
                message: server_error_message(&message),
            }
        })?;
        answers.extend(parsed);
        on_progress(checked + 1, total);
    }

    let mut updated = diff_result.clone();
    apply_decision_answers(&mut updated.corrections, &answers, level);
    Ok(DecisionCheckOutcome {
        checked: total,
        updated,
    })
}

/// Convenience wrapper around [`check_optional_corrections_detailed`].
#[allow(clippy::too_many_arguments)]
pub async fn check_optional_corrections<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DiffResult, String>
where
    F: FnMut(u32, u32) + Send,
{
    check_optional_corrections_detailed(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        level,
        timeout,
        cancel,
        on_progress,
    )
    .await
    .map(|outcome| outcome.updated)
    .map_err(|failure| {
        if failure.message.is_empty() {
            failure.explanation
        } else {
            format!("{} ({})", failure.explanation, failure.message)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{CorrectionSeverity, DiffResult};
    use crate::lint::{DiagnosticSource, Severity};
    use crate::llm::mock_server::{MockResponse, MockServer};
    use crate::llm::prompts::{PROBE_INSTRUCTIONS, PROBE_QUESTION_ID, PROBE_STATE};
    use crate::presets::CorrectionLevel;
    use serde_json::json;

    fn diagnostic(
        source: DiagnosticSource,
        start: usize,
        end: usize,
        category: Category,
    ) -> Diagnostic {
        Diagnostic {
            source,
            start,
            end,
            category,
            message: "Finding.".to_owned(),
            suggestions: Vec::new(),
            severity: Severity::Warning,
            rule: None,
        }
    }

    fn correction_with_category(
        id: &str,
        orig_start: usize,
        orig_end: usize,
        orig: &str,
        replacement: &str,
        category: Category,
    ) -> Correction {
        Correction {
            id: id.to_owned(),
            orig_start,
            orig_end,
            orig: orig.to_owned(),
            replacement: replacement.to_owned(),
            category,
            severity: CorrectionSeverity::Low,
            explanation: None,
            suggestions: Vec::new(),
            needs_review: false,
            optional: false,
        }
    }

    fn correction(
        id: &str,
        orig_start: usize,
        orig_end: usize,
        orig: &str,
        replacement: &str,
    ) -> Correction {
        correction_with_category(id, orig_start, orig_end, orig, replacement, Category::Style)
    }

    #[test]
    fn decision_items_use_original_and_changed_sentence_context() {
        let original = "This is teh best. It is very good.";
        let corrected = "This is the best. It is good.";
        let diagnostics = vec![diagnostic(
            DiagnosticSource::Harper,
            8,
            11,
            Category::Spelling,
        )];
        let result =
            diff::diff_corrections(original, corrected, &diagnostics, CorrectionLevel::Standard);
        let items = build_decision_items(
            original,
            &result.corrections,
            &diagnostics,
            CorrectionLevel::Standard,
        );
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].id, "hunk-2");
        assert_eq!(items[0].original_sentence, "It is very good.");
        assert_eq!(items[0].changed_sentence, "It is good.");
    }

    #[test]
    fn harper_spelling_and_grammar_are_never_eligible_but_vale_and_style_are() {
        let original = "alpha omega gamma delta epsilon zeta eta theta";
        let corrections = vec![
            correction("harper-spelling", 0, 5, "alpha", "omega"),
            correction("harper-grammar", 6, 11, "omega", "alpha"),
            correction("harper-style", 12, 17, "gamma", "delta"),
            correction("vale-spelling", 18, 25, "delta", "epsilon"),
            correction("vale-grammar", 26, 31, "zeta", "omega"),
        ];
        let diagnostics = vec![
            diagnostic(DiagnosticSource::Harper, 0, 5, Category::Spelling),
            diagnostic(DiagnosticSource::Harper, 6, 11, Category::Grammar),
            diagnostic(DiagnosticSource::Harper, 12, 17, Category::Style),
            diagnostic(DiagnosticSource::Vale, 18, 25, Category::Spelling),
            diagnostic(DiagnosticSource::Vale, 26, 31, Category::Grammar),
        ];
        let ids: Vec<String> =
            build_decision_items(original, &corrections, &diagnostics, CorrectionLevel::Light)
                .into_iter()
                .map(|item| item.id)
                .collect();
        assert!(!ids.contains(&"harper-spelling".to_owned()));
        assert!(!ids.contains(&"harper-grammar".to_owned()));
        assert!(ids.contains(&"harper-style".to_owned()));
        assert!(ids.contains(&"vale-spelling".to_owned()));
        assert!(ids.contains(&"vale-grammar".to_owned()));
    }

    #[test]
    fn excluded_categories_whitespace_typography_and_typo_fixes_are_never_checked() {
        let corrections = vec![
            correction_with_category(
                "capitalisation",
                0,
                5,
                "Hello",
                "HELLO",
                Category::Capitalisation,
            ),
            correction("style-capitalisation", 0, 5, "Hello", "HELLO"),
            correction_with_category("punctuation", 5, 6, ",", ";", Category::Punctuation),
            correction("style-punctuation", 5, 13, "Hello,", "Hello;"),
            correction("whitespace", 6, 8, "  ", " "),
            correction("typography", 6, 7, "\"", "“"),
            correction("typo", 9, 12, "teh", "the"),
            correction("word-change", 13, 16, "cat", "canine"),
            correction("phrase", 13, 16, "cat", "feline animal"),
        ];
        let ids: Vec<String> = select_decision_indices(&corrections, &[], CorrectionLevel::Light)
            .into_iter()
            .map(|index| corrections[index].id.clone())
            .collect();
        assert_eq!(ids, vec!["phrase", "word-change"]);
    }

    #[test]
    fn level_rules_limit_light_standard_and_comprehensive_changes() {
        let corrections = vec![
            correction("delete-one", 0, 1, "alpha", ""),
            correction("insert-two", 0, 1, "", "alpha beta"),
            correction("replace-two", 0, 1, "alpha beta", "gamma delta"),
            correction(
                "replace-three",
                0,
                1,
                "alpha beta gamma",
                "delta epsilon zeta",
            ),
            correction("delete-six", 0, 1, "a b c d e f", ""),
            correction("replace-six", 0, 1, "a b c d e f", "g h i j k l"),
        ];

        let light = select_decision_indices(&corrections, &[], CorrectionLevel::Light);
        assert_eq!(light, vec![4, 0, 1, 5, 3, 2]);

        let standard = select_decision_indices(&corrections, &[], CorrectionLevel::Standard);
        let standard_ids: Vec<&str> = standard
            .iter()
            .map(|index| corrections[*index].id.as_str())
            .collect();
        assert!(standard_ids.contains(&"delete-one"));
        assert!(standard_ids.contains(&"delete-six"));
        assert!(standard_ids.contains(&"replace-three"));
        assert!(standard_ids.contains(&"replace-six"));
        assert!(!standard_ids.contains(&"insert-two"));
        assert!(!standard_ids.contains(&"replace-two"));

        let comprehensive =
            select_decision_indices(&corrections, &[], CorrectionLevel::Comprehensive);
        let comprehensive_ids: Vec<&str> = comprehensive
            .iter()
            .map(|index| corrections[*index].id.as_str())
            .collect();
        assert!(comprehensive_ids.contains(&"delete-six"));
        assert!(comprehensive_ids.contains(&"replace-six"));
        assert!(!comprehensive_ids.contains(&"delete-one"));
        assert!(!comprehensive_ids.contains(&"replace-three"));
    }

    #[test]
    fn selection_prioritises_deletions_then_insertions_then_longest_changes_and_caps_at_40() {
        let mut corrections = vec![
            correction(
                "replacement-short",
                0,
                1,
                "alpha beta gamma",
                "delta epsilon zeta",
            ),
            correction("insertion-long", 0, 1, "", "one two three four five"),
            correction("deletion-short", 0, 1, "one", ""),
            correction("insertion-short", 0, 1, "", "one"),
            correction("replacement-long", 0, 1, "a b c d e f g", "h i j k l m n"),
            correction("deletion-long", 0, 1, "one two three four", ""),
        ];
        for index in 0..45 {
            corrections.push(correction(
                &format!("bulk-{index}"),
                0,
                1,
                &format!("old{index}"),
                &format!("different{index}"),
            ));
        }
        let selected = select_decision_indices(&corrections, &[], CorrectionLevel::Light);
        assert_eq!(selected.len(), MAX_DECISION_CHECKS);
        let first_ids: Vec<&str> = selected
            .iter()
            .take(6)
            .map(|index| corrections[*index].id.as_str())
            .collect();
        assert_eq!(
            first_ids,
            vec![
                "deletion-long",
                "deletion-short",
                "insertion-long",
                "insertion-short",
                "replacement-long",
                "replacement-short",
            ]
        );
        assert!(
            !selected
                .iter()
                .any(|index| corrections[*index].id == "bulk-44")
        );
    }

    #[test]
    fn thresholds_depend_on_correction_level() {
        let mut corrections = vec![
            correction("below", 0, 1, "a b c", "d e f"),
            correction("at-low", 0, 1, "a b c", "d e f"),
            correction("at-high", 0, 1, "a b c", "d e f"),
            correction("above", 0, 1, "a b c", "d e f"),
        ];
        let answers = HashMap::from([
            ("below".to_owned(), 0.34),
            ("at-low".to_owned(), 0.35),
            ("at-high".to_owned(), 0.65),
            ("above".to_owned(), 0.66),
        ]);
        for level in [CorrectionLevel::Light, CorrectionLevel::Standard] {
            for correction in &mut corrections {
                correction.optional = false;
            }
            apply_decision_answers(&mut corrections, &answers, level);
            assert!(corrections[0].optional);
            assert!(!corrections[1].optional);
            assert!(!corrections[2].optional);
            assert!(!corrections[3].optional);
        }
        for correction in &mut corrections {
            correction.optional = false;
        }
        apply_decision_answers(&mut corrections, &answers, CorrectionLevel::Comprehensive);
        assert!(!corrections[0].optional);
        assert!(!corrections[1].optional);
        assert!(!corrections[2].optional);
        assert!(corrections[3].optional);
    }

    #[test]
    fn check_optional_corrections_posts_selected_changes_individually_and_reports_progress() {
        let original = "Alpha beta gamma. Delta epsilon zeta.";
        let corrections = vec![
            correction("hunk-1", 0, 16, "Alpha beta gamma", ""),
            correction("hunk-2", 18, 36, "Delta epsilon zeta", "One two three"),
            correction_with_category("period", 36, 37, ".", "!", Category::Punctuation),
        ];
        let diff_result = DiffResult {
            corrections: corrections.clone(),
            added_words: 3,
            removed_words: 6,
        };
        let diagnostics: Vec<Diagnostic> = Vec::new();
        let server = MockServer::start(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v1/systemone");
            let body = request.json();
            assert_eq!(body["model"], "d1");
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            let changes = state["changes"].as_array().unwrap();
            assert_eq!(changes.len(), 1);
            let id = changes[0]["id"].as_str().unwrap().to_owned();
            let questions = body["questions"].as_object().unwrap();
            assert_eq!(questions.len(), 1);
            assert_eq!(questions[&id]["type"], "noul");
            assert_eq!(
                questions[&id]["instructions"],
                prompts::decision_instructions(CorrectionLevel::Standard, &id)
            );
            let score = if id == "hunk-1" { 0.2 } else { 0.8 };
            MockResponse::json(
                200,
                &format!(
                    r#"{{"model":"d1","answers":{{"{id}":{{"type":"noul","noul":{score}}}}},"usage":{{}}}}"#
                ),
            )
        });
        let provider = Provider {
            id: "decision".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut progress = Vec::new();
        let updated = tauri::async_runtime::block_on(check_optional_corrections(
            &provider,
            "d1",
            original,
            &diff_result,
            &diagnostics,
            CorrectionLevel::Standard,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |completed, total| progress.push((completed, total)),
        ))
        .unwrap();
        assert_eq!(progress, vec![(0, 2), (1, 2), (2, 2)]);
        assert_eq!(updated.corrections.len(), 3);
        assert!(updated.corrections[0].optional);
        assert!(!updated.corrections[1].optional);
        assert!(!updated.corrections[2].optional);
        assert_eq!(updated.added_words, diff_result.added_words);
        assert_eq!(updated.removed_words, diff_result.removed_words);
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn check_optional_corrections_can_be_cancelled_between_checks() {
        let original = "Alpha beta. Gamma delta.";
        let corrections = vec![
            correction("hunk-1", 0, 10, "Alpha beta", ""),
            correction("hunk-2", 12, 23, "Gamma delta", ""),
        ];
        let diff_result = DiffResult {
            corrections,
            added_words: 0,
            removed_words: 4,
        };
        let server = MockServer::start(|request| {
            let body = request.json();
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            let id = state["changes"][0]["id"].as_str().unwrap();
            MockResponse::json(
                200,
                &format!(
                    r#"{{"model":"d1","answers":{{"{id}":{{"type":"noul","noul":0.8}}}},"usage":{{}}}}"#
                ),
            )
        });
        let provider = Provider {
            id: "decision".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let cancel = CancellationToken::new();
        let cancel_after_first = cancel.clone();
        let mut progress = Vec::new();
        let result = tauri::async_runtime::block_on(check_optional_corrections(
            &provider,
            "d1",
            original,
            &diff_result,
            &[],
            CorrectionLevel::Standard,
            Duration::from_secs(2),
            &cancel,
            |completed, total| {
                progress.push((completed, total));
                if completed == 1 {
                    cancel_after_first.cancel();
                }
            },
        ));
        assert_eq!(result, Err("Cancelled.".to_owned()));
        assert_eq!(progress, vec![(0, 2), (1, 2)]);
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn check_optional_corrections_uses_comprehensive_question_and_threshold() {
        let original = "One two three four five six.";
        let corrections = vec![correction(
            "hunk-1",
            0,
            27,
            "One two three four five six",
            "Six five four three two one",
        )];
        let diff_result = DiffResult {
            corrections,
            added_words: 6,
            removed_words: 6,
        };
        let server = MockServer::start(|request| {
            let body = request.json();
            let questions = body["questions"].as_object().unwrap();
            assert_eq!(
                questions["hunk-1"]["instructions"],
                prompts::decision_instructions(CorrectionLevel::Comprehensive, "hunk-1")
            );
            MockResponse::json(
                200,
                r#"{"model":"d1","answers":{"hunk-1":{"type":"noul","noul":0.66}},"usage":{}}"#,
            )
        });
        let provider = Provider {
            id: "decision".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let updated = tauri::async_runtime::block_on(check_optional_corrections(
            &provider,
            "d1",
            original,
            &diff_result,
            &[],
            CorrectionLevel::Comprehensive,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert!(updated.corrections[0].optional);
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn check_optional_corrections_returns_errors_for_http_and_payload_failures() {
        let original = "It is very good.";
        let corrected = "It is good.";
        let diff_result =
            diff::diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        for response in [
            MockResponse::json(422, r#"{"detail":"questions must not be empty"}"#),
            MockResponse::json(
                200,
                r#"{"type":"error","error":"max_length_exceeded","message":"Too long."}"#,
            ),
            MockResponse::json(200, r#"{"answers":{}}"#),
        ] {
            let server = MockServer::start(move |_| response.clone());
            let provider = Provider {
                id: "decision".to_owned(),
                base_url: server.url(),
                bearer_token: None,
            };
            let result = tauri::async_runtime::block_on(check_optional_corrections(
                &provider,
                "d1",
                original,
                &diff_result,
                &[],
                CorrectionLevel::Standard,
                Duration::from_secs(2),
                &CancellationToken::new(),
                |_, _| {},
            ));
            assert!(result.is_err());
        }
    }

    #[test]
    fn decision_failures_are_classified_without_using_provider_names() {
        assert_eq!(
            classify_decision_failure("HTTP 404: Not Found"),
            DecisionFailure::NoEndpoint
        );
        assert_eq!(
            classify_decision_failure("HTTP 405: Method Not Allowed"),
            DecisionFailure::NoEndpoint
        );
        assert_eq!(
            classify_decision_failure("HTTP 404: model \"nimble\" not found, try pulling it first"),
            DecisionFailure::UnknownOrNonDecisionModel
        );
        assert_eq!(
            classify_decision_failure("HTTP 400: model 'llama3.2' is not a decision model"),
            DecisionFailure::UnknownOrNonDecisionModel
        );
        assert_eq!(
            classify_decision_failure("HTTP 422: unsupported model or runner"),
            DecisionFailure::UnknownOrNonDecisionModel
        );
        assert_eq!(
            classify_decision_failure("HTTP 400: text and schema must not exceed 64 KiB"),
            DecisionFailure::ServerError
        );
        assert_eq!(
            classify_decision_error(&client::LlmError::Unreachable("down".to_owned())),
            DecisionFailure::Unreachable
        );
        assert_eq!(
            classify_decision_error(&client::LlmError::Timeout(120)),
            DecisionFailure::Timeout
        );
        assert_eq!(
            classify_decision_error(&client::LlmError::InvalidConfig("bad url".to_owned())),
            DecisionFailure::InvalidConfig
        );
    }

    #[test]
    fn probe_endpoint_sends_only_shared_fields_and_ignores_extra_response_fields() {
        let server = MockServer::start(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v1/systemone");
            let body = request.json();
            let mut keys: Vec<&str> = body
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort();
            assert_eq!(keys, vec!["model", "questions", "state"]);
            assert_eq!(body["model"], "typed-d1");
            assert_eq!(body["state"], PROBE_STATE);
            assert_eq!(
                body["questions"],
                json!({ PROBE_QUESTION_ID: { "type": "noul", "instructions": PROBE_INSTRUCTIONS } })
            );
            // Ollama-style extras plus an unrelated answer and metadata.
            MockResponse::json(
                200,
                r#"{
                    "model":"served-nimble-v2",
                    "answers":{
                        "check":{"type":"noul","noul":0.96,"confidence":0.91},
                        "extra":{"type":"choice","choice":"bug","probabilities":{"bug":0.9}}
                    },
                    "usage":{"input_tokens":12,"output_tokens":0},
                    "telemetry":{"backend":"npu"}
                }"#,
            )
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let result = tauri::async_runtime::block_on(probe_endpoint(
            &provider,
            "typed-d1",
            Duration::from_secs(2),
            &CancellationToken::new(),
        ));
        assert!(result.ok);
        assert_eq!(result.model.as_deref(), Some("served-nimble-v2"));
        assert!(result.elapsed_ms.is_some());
        assert_eq!(result.explanation, None);
        assert_eq!(result.message, None);
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn probe_endpoint_accepts_a_typed_model_missing_from_the_model_list() {
        // Some servers (e.g. FastFlowLM) list only chat models on /v1/models;
        // their decision model is never suggested by the model list.
        let server = MockServer::start(|request| match request.path.as_str() {
            "/v1/models" => MockResponse::json(200, r#"{"data":[{"id":"lfm3:1.7b"}]}"#),
            "/v1/systemone" => MockResponse::json(
                200,
                // FastFlowLM d1 replies omit `model` include extra usage fields.
                r#"{"answers":{"check":{"type":"noul","noul":0.88}},"usage":{"input_tokens":20,"output_tokens":0}}"#,
            ),
            other => panic!("unexpected path {other}"),
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let models =
            tauri::async_runtime::block_on(client::list_models(&provider, Duration::from_secs(2)))
                .unwrap();
        assert_eq!(models, vec!["lfm3:1.7b"]);
        assert!(!models.contains(&"d1:2b".to_owned()));

        let result = tauri::async_runtime::block_on(probe_endpoint(
            &provider,
            "d1:2b",
            Duration::from_secs(2),
            &CancellationToken::new(),
        ));
        assert!(result.ok, "{result:?}");
        assert_eq!(result.model.as_deref(), Some("d1:2b"));
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn probe_endpoint_reports_server_message_and_plain_explanation() {
        let cases = [
            (
                MockResponse::json(404, r#"{"detail":"Not Found"}"#),
                DecisionFailure::NoEndpoint,
                "HTTP 404: Not Found",
            ),
            (
                MockResponse::json(
                    404,
                    r#"{"error":"model \"nimble\" not found, try pulling it first"}"#,
                ),
                DecisionFailure::UnknownOrNonDecisionModel,
                "HTTP 404: model \"nimble\" not found, try pulling it first",
            ),
            (
                MockResponse::json(
                    400,
                    r#"{"error":"model 'llama3.2' is not a decision model"}"#,
                ),
                DecisionFailure::UnknownOrNonDecisionModel,
                "HTTP 400: model 'llama3.2' is not a decision model",
            ),
            (
                MockResponse::json(422, r#"{"detail":"unsupported model or runner"}"#),
                DecisionFailure::UnknownOrNonDecisionModel,
                "HTTP 422: unsupported model or runner",
            ),
            (
                MockResponse::json(
                    200,
                    r#"{"type":"error","error":"max_length_exceeded","message":"Too long."}"#,
                ),
                DecisionFailure::ServerError,
                "max_length_exceeded: Too long.",
            ),
            (
                MockResponse::json(
                    200,
                    r#"{"answers":{"check":{"type":"error","error":"max_length_exceeded","message":"Prompt exceeded limit."}}}"#,
                ),
                DecisionFailure::ServerError,
                "max_length_exceeded: Prompt exceeded limit.",
            ),
        ];
        for (response, kind, expected_message) in cases {
            let server = MockServer::start(move |_| response.clone());
            let provider = Provider {
                id: "generic".to_owned(),
                base_url: server.url(),
                bearer_token: None,
            };
            let result = tauri::async_runtime::block_on(probe_endpoint(
                &provider,
                "d1",
                Duration::from_secs(2),
                &CancellationToken::new(),
            ));
            assert!(!result.ok, "{result:?}");
            assert_eq!(result.explanation.as_deref(), Some(kind.explanation()));
            assert_eq!(result.message.as_deref(), Some(expected_message));
        }
    }

    #[test]
    fn probe_endpoint_reports_unreachable_and_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: format!("http://{addr}"),
            bearer_token: None,
        };
        let result = tauri::async_runtime::block_on(probe_endpoint(
            &provider,
            "d1",
            Duration::from_millis(400),
            &CancellationToken::new(),
        ));
        assert!(!result.ok);
        assert_eq!(
            result.explanation.as_deref(),
            Some(DecisionFailure::Unreachable.explanation())
        );
        assert!(
            result
                .message
                .unwrap_or_default()
                .contains("Could not reach")
        );

        let server = MockServer::start(|_| MockResponse::Slow {
            delay_ms: 400,
            status: 200,
            body: r#"{"answers":{"check":{"type":"noul","noul":0.9}}}"#.to_owned(),
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let result = tauri::async_runtime::block_on(probe_endpoint(
            &provider,
            "d1",
            Duration::from_millis(80),
            &CancellationToken::new(),
        ));
        assert!(!result.ok);
        assert_eq!(
            result.explanation.as_deref(),
            Some(DecisionFailure::Timeout.explanation())
        );
    }

    #[test]
    fn probe_endpoint_allows_a_slow_first_load() {
        let server = MockServer::start(|_| MockResponse::Slow {
            delay_ms: 300,
            status: 200,
            body: r#"{"answers":{"check":{"type":"noul","noul":0.9}},"usage":{"input_tokens":10}}"#
                .to_owned(),
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let result = tauri::async_runtime::block_on(probe_endpoint(
            &provider,
            "d1",
            Duration::from_secs(2),
            &CancellationToken::new(),
        ));
        assert!(result.ok, "{result:?}");
        assert!(result.elapsed_ms.unwrap_or(0) >= 250);
    }

    #[test]
    fn check_optional_corrections_detailed_accepts_extra_fields_and_reports_count() {
        let original = "It is very good.";
        let corrected = "It is good.";
        let diff_result =
            diff::diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        let server = MockServer::start(|request| {
            let body = request.json();
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            assert_eq!(state["changes"].as_array().unwrap().len(), 1);
            MockResponse::json(
                200,
                r#"{
                    "model":"different-served-model",
                    "answers":{"hunk-1":{"type":"noul","noul":0.2,"confidence":0.8}},
                    "usage":{"input_tokens":25,"output_tokens":0},
                    "other":{"type":"score","score":1.5,"legend":{"0":"low"}}
                }"#,
            )
        });
        let provider = Provider {
            id: "generic".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let outcome = tauri::async_runtime::block_on(check_optional_corrections_detailed(
            &provider,
            "d1",
            original,
            &diff_result,
            &[],
            CorrectionLevel::Standard,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert_eq!(outcome.checked, 1);
        assert!(outcome.updated.corrections[0].optional);
    }
}
