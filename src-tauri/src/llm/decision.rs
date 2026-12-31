//! Optional decision-model check for LLM corrections.
//!
//! After the diff is shown, eligible changed sentence groups are sent to the
//! shared System One decision endpoint (batched per request where supported,
//! with automatic single-item fallback) asking whether the revised sentence
//! changes what the author means. Only confident yeses mark the sentence's
//! eligible edits optional. Changes in excluded categories, case, punctuation,
//! whitespace or typography-only edits, Harper spelling/grammar fixes, small
//! single-word typo fixes, and edits already rejected by Stage 5 guards are
//! never sent.
//!
//! When enabled with `fallback_to_main_model` and no System One endpoint is
//! configured (or the server has no `/v1/systemone`), a lightweight JSON critic
//! pass on the configured proofreading model checks only large sentence
//! rewrites.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::analysis::stats::sentence_spans;
use crate::diff::{self, Correction, CorrectionAlternative, CorrectionSeverity, DiffResult, SentenceGroup};
use crate::feedback::{
    self, DEFAULT_VOICE_HISTORY_EXAMPLES, FeedbackEntry, VoiceHistoryExample, VoiceHistoryQuery,
};
use crate::lint::{Category, Diagnostic, DiagnosticSource, Severity as DiagnosticSeverity, dictionary};
use crate::offsets::utf16_to_byte;
use crate::settings::Provider;

use super::client::{self, CancellationToken};
use super::json;
use super::prompts::{self, AdjudicationPromptItem, DecisionPromptItem};

/// Mark a sentence group's eligible corrections optional at or above this
/// "changes author's meaning?" probability (calibrated in Stage 7 against
/// `d3:mini` on 24 controlled cases + 58 real baseline edits: 0% FP, F1 0.800).
pub const MEANING_CHANGE_THRESHOLD: f64 = 0.60;

/// Minimum `choice` probability for Stage 8 two-way adjudication (`original`
/// vs. `linter`) to surface a missed linter fix as an optional suggestion.
pub const ADJUDICATION_TWO_WAY_LINTER_THRESHOLD: f64 = 0.70;

/// Minimum `choice` probability for Stage 8 three-way adjudication (`original`
/// vs. `model` vs. `linter`) to surface the linter's competing edit as a
/// one-click alternative on the card.
pub const ADJUDICATION_THREE_WAY_LINTER_THRESHOLD: f64 = 0.55;

/// Minimum `choice` probability for Stage 8 three-way adjudication (`original`
/// vs. `model` vs. `linter`) to mark the model's edit optional in favour of
/// keeping the author's original.
pub const ADJUDICATION_THREE_WAY_ORIGINAL_THRESHOLD: f64 = 0.60;

/// Maximum number of changed sentence groups batched into one `/v1/systemone`
/// request. Stage 7 live calibration on FastFlowLM `d3:mini` showed single-item
/// requests (`1`) are ~2x faster than batch-6 (516 ms/item vs 1,053–1,295 ms/item)
/// and eliminate cross-sentence score drift (up to ±0.33).
pub const DECISION_BATCH_SIZE: usize = 1;

/// Maximum number of large sentence rewrites batched into one chat completion
/// when using the optional main-model JSON critic fallback.
pub const MEANING_CRITIC_BATCH_SIZE: usize = 6;

/// Minimum changed words in a sentence group for the lightweight main-model
/// JSON critic fallback to inspect it.
pub const LARGE_REWRITE_MIN_CHANGED_WORDS: usize = 3;

/// Minimum fraction of original sentence words changed for the lightweight
/// main-model JSON critic fallback to inspect it.
pub const LARGE_REWRITE_MIN_RATIO: f64 = 0.25;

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
    pub kind: Option<DecisionFailure>,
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

/// One changed sentence group selected for the Stage 5 meaning-change check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentenceDecisionCandidate {
    pub group_id: String,
    pub item: DecisionPromptItem,
    pub eligible_correction_indices: Vec<usize>,
    kind: ChangeKind,
    pub span_words: usize,
    pub sentence_words: usize,
    order: usize,
}

fn rewrite_span(original: &str, range: &Range<usize>, corrections: &[&Correction]) -> String {
    let mut output = String::new();
    let mut cursor = range.start;
    for correction in corrections {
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
    let kind = if (old_words > 0 && new_words == 0) || diff::is_substantive_deletion(orig, replacement)
    {
        ChangeKind::Deletion
    } else if old_words == 0 && new_words > 0 {
        ChangeKind::Insertion
    } else {
        ChangeKind::Replacement
    };
    Some((kind, old_words.max(new_words)))
}

fn candidate_for(
    index: usize,
    correction: &Correction,
    diagnostics: &[Diagnostic],
) -> Option<DecisionCandidate> {
    if correction.protected || correction.guard_rejected {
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
    Some(DecisionCandidate {
        index,
        kind,
        span_words,
    })
}

/// Indices into `corrections` eligible for the decision check, in priority
/// order: deletions, then insertions, then the longest changes. Unlimited.
pub fn select_decision_indices(
    corrections: &[Correction],
    diagnostics: &[Diagnostic],
) -> Vec<usize> {
    let mut candidates: Vec<DecisionCandidate> = corrections
        .iter()
        .enumerate()
        .filter_map(|(index, correction)| candidate_for(index, correction, diagnostics))
        .collect();
    candidates.sort_by(|a, b| {
        a.kind
            .priority()
            .cmp(&b.kind.priority())
            .then_with(|| b.span_words.cmp(&a.span_words))
            .then_with(|| a.index.cmp(&b.index))
    });
    candidates
        .into_iter()
        .map(|candidate| candidate.index)
        .collect()
}

/// Select changed sentence groups that contain at least one eligible
/// correction, in priority order: deletions, then insertions, then largest
/// changed word spans; ties keep document order. Unlimited.
pub fn select_decision_groups(
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
) -> Vec<SentenceDecisionCandidate> {
    if diff_result.corrections.is_empty() {
        return Vec::new();
    }
    let computed_groups: Vec<SentenceGroup>;
    let groups: &[SentenceGroup] = if diff_result.groups.is_empty() {
        computed_groups = diff::group_corrections_by_sentence(original, &diff_result.corrections);
        &computed_groups
    } else {
        &diff_result.groups
    };
    let index_by_id: HashMap<&str, usize> = diff_result
        .corrections
        .iter()
        .enumerate()
        .map(|(index, c)| (c.id.as_str(), index))
        .collect();

    let mut selected = Vec::new();
    for (order, group) in groups.iter().enumerate() {
        let mut eligible_indices = Vec::new();
        let mut group_corrections: Vec<&Correction> = Vec::new();
        let mut best_kind: Option<ChangeKind> = None;
        let mut span_words = 0usize;

        for id in &group.correction_ids {
            let Some(&index) = index_by_id.get(id.as_str()) else {
                continue;
            };
            let correction = &diff_result.corrections[index];
            group_corrections.push(correction);
            if let Some(candidate) = candidate_for(index, correction, diagnostics) {
                eligible_indices.push(index);
                span_words += candidate.span_words;
                best_kind = Some(match best_kind {
                    Some(prev) if prev.priority() <= candidate.kind.priority() => prev,
                    _ => candidate.kind,
                });
            }
        }
        let Some(kind) = best_kind else {
            continue;
        };

        let start = utf16_to_byte(original, group.orig_start);
        let end = utf16_to_byte(original, group.orig_end);
        let range = start.min(original.len())..end.min(original.len());
        let original_sentence = if group.orig.is_empty() {
            original.get(range.clone()).unwrap_or_default().trim().to_owned()
        } else {
            group.orig.trim().to_owned()
        };
        let changed_sentence = rewrite_span(original, &range, &group_corrections)
            .trim()
            .to_owned();
        if original_sentence.is_empty() && changed_sentence.is_empty() {
            continue;
        }
        let sentence_words = diff::count_words(&original_sentence);
        selected.push(SentenceDecisionCandidate {
            group_id: group.id.clone(),
            item: DecisionPromptItem {
                id: group.id.clone(),
                original_sentence,
                changed_sentence,
            },
            eligible_correction_indices: eligible_indices,
            kind,
            span_words,
            sentence_words,
            order,
        });
    }

    selected.sort_by(|a, b| {
        a.kind
            .priority()
            .cmp(&b.kind.priority())
            .then_with(|| b.span_words.cmp(&a.span_words))
            .then_with(|| a.order.cmp(&b.order))
    });
    selected
}

/// Build the sentence-group items for the selected corrections, in priority
/// order.
pub fn build_decision_items(
    original: &str,
    corrections: &[Correction],
    diagnostics: &[Diagnostic],
) -> Vec<DecisionPromptItem> {
    let diff_result = DiffResult {
        corrections: corrections.to_vec(),
        groups: diff::group_corrections_by_sentence(original, corrections),
        added_words: 0,
        removed_words: 0,
    };
    select_decision_groups(original, &diff_result, diagnostics)
        .into_iter()
        .map(|candidate| candidate.item)
        .collect()
}

/// True when a sentence group is a large/substantive rewrite worth checking
/// with the optional main-model JSON critic fallback.
pub fn is_large_sentence_rewrite(candidate: &SentenceDecisionCandidate) -> bool {
    if candidate.span_words >= LARGE_REWRITE_MIN_CHANGED_WORDS {
        return true;
    }
    candidate.sentence_words > 0
        && (candidate.span_words as f64 / candidate.sentence_words as f64)
            >= LARGE_REWRITE_MIN_RATIO
}

/// Whether a "Does the revised sentence change what the author means?" score
/// is a confident yes that should mark the sentence's eligible edits optional.
pub fn should_mark_optional(score: f64) -> bool {
    score >= MEANING_CHANGE_THRESHOLD
}

/// Mark eligible corrections in sentence groups flagged as meaning-changing as
/// optional. Unchecked corrections in the same sentence stay untouched.
pub fn apply_decision_group_flags(
    corrections: &mut [Correction],
    candidates: &[SentenceDecisionCandidate],
    flagged_groups: &HashMap<String, bool>,
) {
    for candidate in candidates {
        if flagged_groups
            .get(&candidate.group_id)
            .copied()
            .unwrap_or(false)
        {
            for &index in &candidate.eligible_correction_indices {
                if let Some(correction) = corrections.get_mut(index) {
                    correction.optional = true;
                }
            }
        }
    }
}

/// Mark corrections whose direct score meets the meaning-change threshold as
/// optional.
pub fn apply_decision_answers(corrections: &mut [Correction], answers: &HashMap<String, f64>) {
    for correction in corrections {
        if answers
            .get(&correction.id)
            .is_some_and(|score| should_mark_optional(*score))
        {
            correction.optional = true;
        }
    }
}

/// True when a multi-item batch error looks like the server rejected batching
/// or hit a prompt-length limit, so retrying items individually can succeed.
fn should_fallback_to_single_item(kind: DecisionFailure) -> bool {
    matches!(kind, DecisionFailure::ServerError)
}

async fn run_systemone_batch(
    provider: &Provider,
    model: &str,
    items: &[DecisionPromptItem],
    history: &[VoiceHistoryExample],
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<HashMap<String, f64>, (DecisionFailure, String)> {
    let state = prompts::build_decision_state_with_history(items, history);
    let questions = prompts::build_decision_questions_with_history(items, !history.is_empty());
    let raw = client::decision(provider, model, &state, questions, timeout, cancel)
        .await
        .map_err(|error| (classify_decision_error(&error), decision_error_message(&error)))?;
    let expected: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    json::parse_decision_answers(&raw, &expected).map_err(|message| {
        (
            classify_decision_failure(&message),
            server_error_message(&message),
        )
    })
}

/// Score one decision item directly against `/v1/systemone`, optionally
/// injecting retrieved Stage 11 read-only `VoiceHistoryExample`s.
pub async fn score_decision_item_with_history(
    provider: &Provider,
    model: &str,
    item: &DecisionPromptItem,
    history: &[VoiceHistoryExample],
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<f64, (DecisionFailure, String)> {
    let mut parsed = run_systemone_batch(
        provider,
        model,
        std::slice::from_ref(item),
        history,
        timeout,
        cancel,
    )
    .await?;
    parsed.remove(&item.id).ok_or_else(|| {
        (
            DecisionFailure::ServerError,
            format!("the decision response is missing an answer for “{}”", item.id),
        )
    })
}

fn build_decision_history_query(
    candidate: &SentenceDecisionCandidate,
    corrections: &[Correction],
) -> VoiceHistoryQuery {
    let mut orig_parts = Vec::new();
    let mut repl_parts = Vec::new();
    let mut categories = Vec::new();
    let mut protected = false;
    let mut guard_rejected = false;
    let mut optional = false;

    for &idx in &candidate.eligible_correction_indices {
        let Some(c) = corrections.get(idx) else {
            continue;
        };
        orig_parts.push(c.orig.as_str());
        repl_parts.push(c.replacement.as_str());
        if !categories.contains(&c.category) {
            categories.push(c.category);
        }
        protected |= c.protected;
        guard_rejected |= c.guard_rejected;
        optional |= c.optional;
    }

    VoiceHistoryQuery {
        original_sentence: candidate.item.original_sentence.clone(),
        revised_sentence: candidate.item.changed_sentence.clone(),
        orig_span: orig_parts.join(" | "),
        replacement_span: repl_parts.join(" | "),
        categories,
        protected,
        guard_rejected,
        optional,
    }
}

/// Ask the configured System One decision model about every eligible changed
/// sentence group, batching up to [`DECISION_BATCH_SIZE`] groups per request
/// and falling back cleanly to single-item requests if a server rejects
/// multi-question batches. Failures return an error so the caller can leave
/// the original corrections unchanged.
/// `on_progress(completed, total)` is called at the start and after each batch
/// or single-item check.
#[allow(clippy::too_many_arguments)]
pub async fn check_optional_corrections_detailed<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    check_optional_corrections_with_history(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        &[],
        timeout,
        cancel,
        on_progress,
    )
    .await
}

/// Same as [`check_optional_corrections_detailed`], additionally retrieving top
/// similar past author decisions from `voice_history` (already resolved via
/// `feedback::resolve_final_decisions`) when non-empty.
#[allow(clippy::too_many_arguments)]
pub async fn check_optional_corrections_with_history<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    voice_history: &[FeedbackEntry],
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    check_optional_corrections_with_batch_size(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        voice_history,
        timeout,
        DECISION_BATCH_SIZE,
        cancel,
        on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn check_optional_corrections_with_batch_size<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    voice_history: &[FeedbackEntry],
    timeout: Duration,
    batch_size: usize,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    let candidates = select_decision_groups(original, diff_result, diagnostics);
    if candidates.is_empty() {
        return Ok(DecisionCheckOutcome {
            checked: 0,
            updated: diff_result.clone(),
        });
    }

    let total = candidates.len() as u32;
    on_progress(0, total);
    let mut answers = HashMap::with_capacity(candidates.len());
    let mut completed = 0u32;
    let mut batching_supported = voice_history.is_empty();
    let effective_batch = if voice_history.is_empty() {
        batch_size.max(1)
    } else {
        1
    };

    for chunk in candidates.chunks(effective_batch) {
        if cancel.is_cancelled() {
            return Err(DecisionCheckFailure {
                checked: completed,
                kind: None,
                explanation: "Cancelled.".to_owned(),
                message: String::new(),
            });
        }

        if batching_supported && chunk.len() > 1 {
            let batch_items: Vec<DecisionPromptItem> =
                chunk.iter().map(|candidate| candidate.item.clone()).collect();
            match run_systemone_batch(provider, model, &batch_items, &[], timeout, cancel).await {
                Ok(parsed) => {
                    answers.extend(parsed);
                    completed += chunk.len() as u32;
                    on_progress(completed, total);
                    continue;
                }
                Err(_) if cancel.is_cancelled() => {
                    return Err(DecisionCheckFailure {
                        checked: completed,
                        kind: None,
                        explanation: "Cancelled.".to_owned(),
                        message: String::new(),
                    });
                }
                Err((kind, message)) => {
                    if !should_fallback_to_single_item(kind) {
                        return Err(DecisionCheckFailure {
                            checked: completed,
                            kind: Some(kind),
                            explanation: kind.explanation().to_owned(),
                            message,
                        });
                    }
                    // Server rejected multi-item batch (e.g. max_length_exceeded
                    // or single-question-only runner); fall back cleanly to one
                    // sentence group per request for this and remaining chunks.
                    batching_supported = false;
                }
            }
        }

        for candidate in chunk {
            if cancel.is_cancelled() {
                return Err(DecisionCheckFailure {
                    checked: completed,
                    kind: None,
                    explanation: "Cancelled.".to_owned(),
                    message: String::new(),
                });
            }
            let retrieved = if voice_history.is_empty() {
                Vec::new()
            } else {
                let query = build_decision_history_query(candidate, &diff_result.corrections);
                feedback::retrieve_similar_examples(
                    &query,
                    voice_history,
                    DEFAULT_VOICE_HISTORY_EXAMPLES,
                )
            };
            let parsed = run_systemone_batch(
                provider,
                model,
                std::slice::from_ref(&candidate.item),
                &retrieved,
                timeout,
                cancel,
            )
            .await
            .map_err(|(kind, message)| {
                if cancel.is_cancelled() {
                    DecisionCheckFailure {
                        checked: completed,
                        kind: None,
                        explanation: "Cancelled.".to_owned(),
                        message: String::new(),
                    }
                } else {
                    DecisionCheckFailure {
                        checked: completed,
                        kind: Some(kind),
                        explanation: kind.explanation().to_owned(),
                        message,
                    }
                }
            })?;
            answers.extend(parsed);
            completed += 1;
            on_progress(completed, total);
        }
    }

    let flagged: HashMap<String, bool> = answers
        .into_iter()
        .map(|(id, score)| (id, should_mark_optional(score)))
        .collect();
    let mut updated = diff_result.clone();
    apply_decision_group_flags(&mut updated.corrections, &candidates, &flagged);
    Ok(DecisionCheckOutcome {
        checked: total,
        updated,
    })
}

/// Optional lightweight main-model JSON critic fallback for large sentence
/// rewrites when no System One server is configured or available.
#[allow(clippy::too_many_arguments)]
pub async fn check_large_rewrites_with_main_model<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    let candidates: Vec<SentenceDecisionCandidate> =
        select_decision_groups(original, diff_result, diagnostics)
            .into_iter()
            .filter(is_large_sentence_rewrite)
            .collect();
    if candidates.is_empty() {
        return Ok(DecisionCheckOutcome {
            checked: 0,
            updated: diff_result.clone(),
        });
    }

    let total = candidates.len() as u32;
    on_progress(0, total);
    let mut flagged: HashMap<String, bool> = HashMap::with_capacity(candidates.len());
    let mut completed = 0u32;
    let system_prompt = prompts::build_meaning_critic_system_prompt();
    let schema = prompts::meaning_critic_response_schema();

    for chunk in candidates.chunks(MEANING_CRITIC_BATCH_SIZE) {
        if cancel.is_cancelled() {
            return Err(DecisionCheckFailure {
                checked: completed,
                kind: None,
                explanation: "Cancelled.".to_owned(),
                message: String::new(),
            });
        }
        let items: Vec<DecisionPromptItem> = chunk.iter().map(|c| c.item.clone()).collect();
        let user_message = prompts::build_meaning_critic_user_message(&items);
        let outcome = client::stream_json_chat(
            provider,
            model,
            &system_prompt,
            &user_message,
            0.0,
            timeout,
            cancel,
            "meaning_check",
            &schema,
            |_| {},
        )
        .await
        .map_err(|error| {
            if matches!(error, client::LlmError::Cancelled) || cancel.is_cancelled() {
                DecisionCheckFailure {
                    checked: completed,
                    kind: None,
                    explanation: "Cancelled.".to_owned(),
                    message: String::new(),
                }
            } else {
                let kind = classify_decision_error(&error);
                DecisionCheckFailure {
                    checked: completed,
                    kind: Some(kind),
                    explanation: kind.explanation().to_owned(),
                    message: decision_error_message(&error),
                }
            }
        })?;
        let expected: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        let parsed = json::parse_meaning_critic(&outcome.cleanup.text, &expected).map_err(
            |message| DecisionCheckFailure {
                checked: completed,
                kind: Some(DecisionFailure::ServerError),
                explanation: "Couldn't read the meaning check response.".to_owned(),
                message,
            },
        )?;
        flagged.extend(parsed);
        completed += chunk.len() as u32;
        on_progress(completed, total);
    }

    let mut updated = diff_result.clone();
    apply_decision_group_flags(&mut updated.corrections, &candidates, &flagged);
    Ok(DecisionCheckOutcome {
        checked: total,
        updated,
    })
}

/// Kind of Stage 8 disagreement between a rule-based linter and the
/// proofreading model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisagreementKind {
    /// Linter flagged a substantive spelling/grammar error with a suggestion
    /// that the proofreading model left completely unchanged.
    MissedError {
        orig_start: usize,
        orig_end: usize,
        orig: String,
        linter_replacement: String,
        category: Category,
        severity: CorrectionSeverity,
        source: String,
        message: String,
    },
    /// Linter and proofreading model proposed different replacements for an
    /// overlapping span.
    CompetingEdit {
        correction_index: usize,
        linter_replacement: String,
        source: String,
        message: String,
    },
}

/// One Stage 8 disagreement candidate ready for System One `choice`
/// adjudication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisagreementCandidate {
    pub id: String,
    pub item: AdjudicationPromptItem,
    pub kind: DisagreementKind,
}

fn source_label(source: DiagnosticSource) -> &'static str {
    match source {
        DiagnosticSource::Harper => "Harper",
        DiagnosticSource::LanguageTool => "LanguageTool",
        DiagnosticSource::Vale => "Vale",
    }
}

fn diagnostic_source_priority(source: DiagnosticSource, category: Category) -> u8 {
    match (source, category) {
        // LanguageTool's grammar/confusables engine outranks Harper on Grammar;
        // Harper's UK dictionary + personal dictionary outranks LT on Spelling.
        (DiagnosticSource::LanguageTool, Category::Grammar) => 0,
        (DiagnosticSource::Harper, Category::Grammar) => 1,
        (DiagnosticSource::Harper, _) => 0,
        (DiagnosticSource::LanguageTool, _) => 1,
        (DiagnosticSource::Vale, _) => 2,
    }
}

fn diagnostic_category_priority(category: Category) -> u8 {
    match category {
        Category::Spelling => 0,
        Category::Grammar => 1,
        Category::Capitalisation => 2,
        Category::Punctuation => 3,
        Category::Style => 4,
    }
}

fn spans_overlap_utf16(a_start: usize, a_end: usize, b_start: usize, b_end: usize) -> bool {
    if a_start == a_end {
        b_start <= a_start && a_start < b_end
    } else if b_start == b_end {
        a_start <= b_start && b_start < a_end
    } else {
        a_start < b_end && b_start < a_end
    }
}

fn containing_sentence_range(original: &str, byte_start: usize, byte_end: usize) -> Range<usize> {
    let spans = sentence_spans(original);
    for span in &spans {
        if span.start <= byte_start && byte_end <= span.end {
            return span.clone();
        }
    }
    let mut start = byte_start;
    let mut end = byte_end;
    for span in &spans {
        if span.start < byte_end && byte_start < span.end {
            start = start.min(span.start);
            end = end.max(span.end);
        }
    }
    start.min(original.len())..end.min(original.len())
}

fn replace_byte_range_in_slice(
    original: &str,
    sentence_range: &Range<usize>,
    target_start: usize,
    target_end: usize,
    replacement: &str,
) -> String {
    let start = target_start.clamp(sentence_range.start, sentence_range.end);
    let end = target_end.clamp(start, sentence_range.end);
    let mut out = String::with_capacity(sentence_range.len() + replacement.len());
    out.push_str(&original[sentence_range.start..start]);
    out.push_str(replacement);
    out.push_str(&original[end..sentence_range.end]);
    out.trim().to_owned()
}

fn is_in_personal_dictionary(orig_span: &str, dictionary_set: &HashSet<String>) -> bool {
    if dictionary_set.is_empty() {
        return false;
    }
    if dictionary_set.contains(&orig_span.trim().to_lowercase()) {
        return true;
    }
    dictionary::normalize_term(orig_span)
        .map(|term| dictionary_set.contains(&term.to_lowercase()))
        .unwrap_or(false)
}

/// Extract Stage 8 disagreement candidates between substantive linter findings
/// (`Spelling` or `Grammar` with a replacement suggestion) and the proofreading
/// model's diff. Personal dictionary terms and protected/guard-rejected spans
/// are always skipped.
pub fn select_disagreements(
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    dictionary_terms: &[String],
) -> Vec<DisagreementCandidate> {
    select_disagreements_with_protected(
        original,
        diff_result,
        diagnostics,
        dictionary_terms,
        crate::settings::ProtectedSpansConfig::default(),
    )
}

/// Same as [`select_disagreements`], using the caller's per-category
/// protected-span toggles.
pub fn select_disagreements_with_protected(
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    dictionary_terms: &[String],
    protected_spans: crate::settings::ProtectedSpansConfig,
) -> Vec<DisagreementCandidate> {
    let dictionary_set: HashSet<String> = dictionary_terms
        .iter()
        .filter_map(|term| dictionary::normalize_term(term).map(|clean| clean.to_lowercase()))
        .collect();

    // Keep substantive Spelling/Grammar diagnostics that offer a real
    // replacement different from the original text and aren't in the personal
    // dictionary.
    let mut qualifying: Vec<(&Diagnostic, usize, usize, String, String)> = Vec::new();
    for diagnostic in diagnostics {
        if !matches!(diagnostic.category, Category::Spelling | Category::Grammar) {
            continue;
        }
        if diagnostic.start >= diagnostic.end {
            continue;
        }
        let byte_start = utf16_to_byte(original, diagnostic.start);
        let byte_end = utf16_to_byte(original, diagnostic.end);
        if byte_start >= byte_end || byte_end > original.len() {
            continue;
        }
        let orig_span = &original[byte_start..byte_end];
        if orig_span.trim().is_empty() || is_in_personal_dictionary(orig_span, &dictionary_set) {
            continue;
        }
        let Some(suggestion) = diagnostic.suggestions.iter().find(|s| {
            let trimmed = s.replacement.trim();
            !trimmed.is_empty()
                && s.replacement != orig_span
                && !diff::differs_only_in_whitespace_or_typography(orig_span, &s.replacement)
        }) else {
            continue;
        };
        qualifying.push((
            diagnostic,
            byte_start,
            byte_end,
            orig_span.to_owned(),
            suggestion.replacement.clone(),
        ));
    }

    // Rank highest-priority diagnostics first so overlapping findings keep one
    // authoritative linter suggestion (LT > Harper on Grammar, Harper > LT on
    // Spelling, both > Vale).
    qualifying.sort_by_key(|(diag, _, _, _, _)| {
        (
            diagnostic_source_priority(diag.source, diag.category),
            diagnostic_category_priority(diag.category),
            std::cmp::Reverse(diag.end - diag.start),
            diag.start,
        )
    });

    let mut deduped: Vec<(&Diagnostic, usize, usize, String, String)> = Vec::new();
    for item in qualifying {
        let overlaps_chosen = deduped.iter().any(|(chosen, _, _, _, _)| {
            spans_overlap_utf16(chosen.start, chosen.end, item.0.start, item.0.end)
        });
        if !overlaps_chosen {
            deduped.push(item);
        }
    }
    deduped.sort_by_key(|(diag, _, _, _, _)| (diag.start, diag.end));

    let mut candidates = Vec::new();
    for (diagnostic, diag_byte_start, diag_byte_end, orig_span, suggestion) in deduped {
        let overlapping: Vec<usize> = diff_result
            .corrections
            .iter()
            .enumerate()
            .filter_map(|(index, correction)| {
                spans_overlap_utf16(
                    correction.orig_start,
                    correction.orig_end,
                    diagnostic.start,
                    diagnostic.end,
                )
                .then_some(index)
            })
            .collect();

        let source = source_label(diagnostic.source).to_owned();
        let message = diagnostic.message.trim().to_owned();

        match overlapping.as_slice() {
            // Trigger 1: linter flagged a substantive error that the model left unchanged.
            [] => {
                if diff::span_is_protected_with_config(
                    original,
                    diagnostic.start,
                    diagnostic.end,
                    protected_spans,
                ) {
                    continue;
                }
                let sentence_range =
                    containing_sentence_range(original, diag_byte_start, diag_byte_end);
                let original_sentence = original[sentence_range.clone()].trim().to_owned();
                let linter_sentence = replace_byte_range_in_slice(
                    original,
                    &sentence_range,
                    diag_byte_start,
                    diag_byte_end,
                    &suggestion,
                );
                if original_sentence.is_empty() || linter_sentence == original_sentence {
                    continue;
                }
                let id = format!("disagree-{}", candidates.len() + 1);
                let severity = if diagnostic.severity == DiagnosticSeverity::Error {
                    CorrectionSeverity::High
                } else {
                    CorrectionSeverity::Medium
                };
                candidates.push(DisagreementCandidate {
                    id: id.clone(),
                    item: AdjudicationPromptItem {
                        id,
                        original_sentence,
                        model_sentence: None,
                        linter_sentence,
                        linter_source: source.clone(),
                        linter_note: message.clone(),
                    },
                    kind: DisagreementKind::MissedError {
                        orig_start: diagnostic.start,
                        orig_end: diagnostic.end,
                        orig: orig_span,
                        linter_replacement: suggestion,
                        category: diagnostic.category,
                        severity,
                        source,
                        message,
                    },
                });
            }
            // Trigger 2: linter and model proposed competing replacements for the same span.
            [corr_index] => {
                let correction = &diff_result.corrections[*corr_index];
                if correction.protected || correction.guard_rejected {
                    continue;
                }
                // Only adjudicate when the diagnostic lies cleanly within the
                // correction's original span so swapping the replacement is
                // exact and never corrupts surrounding words.
                if diagnostic.start < correction.orig_start || diagnostic.end > correction.orig_end
                {
                    continue;
                }
                let corr_byte_start = utf16_to_byte(original, correction.orig_start);
                let corr_byte_end = utf16_to_byte(original, correction.orig_end);
                if corr_byte_start > diag_byte_start
                    || diag_byte_end > corr_byte_end
                    || corr_byte_end > original.len()
                {
                    continue;
                }
                let mut linter_replacement =
                    String::with_capacity(correction.orig.len() + suggestion.len());
                linter_replacement.push_str(&original[corr_byte_start..diag_byte_start]);
                linter_replacement.push_str(&suggestion);
                linter_replacement.push_str(&original[diag_byte_end..corr_byte_end]);

                if linter_replacement == correction.replacement
                    || diff::differs_only_in_whitespace_or_typography(
                        &correction.replacement,
                        &linter_replacement,
                    )
                {
                    continue;
                }

                let sentence_range =
                    containing_sentence_range(original, corr_byte_start, corr_byte_end);
                let original_sentence = original[sentence_range.clone()].trim().to_owned();
                let sentence_corrections: Vec<&Correction> = diff_result
                    .corrections
                    .iter()
                    .filter(|c| {
                        let s = utf16_to_byte(original, c.orig_start);
                        let e = utf16_to_byte(original, c.orig_end);
                        s >= sentence_range.start && e <= sentence_range.end
                    })
                    .collect();
                let model_sentence = rewrite_span(original, &sentence_range, &sentence_corrections)
                    .trim()
                    .to_owned();
                let mut linter_corr = correction.clone();
                linter_corr.replacement = linter_replacement.clone();
                let linter_sentence_corrections: Vec<&Correction> = diff_result
                    .corrections
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, c)| {
                        let s = utf16_to_byte(original, c.orig_start);
                        let e = utf16_to_byte(original, c.orig_end);
                        if s >= sentence_range.start && e <= sentence_range.end {
                            if idx == *corr_index {
                                Some(&linter_corr)
                            } else {
                                Some(c)
                            }
                        } else {
                            None
                        }
                    })
                    .collect();
                let linter_sentence =
                    rewrite_span(original, &sentence_range, &linter_sentence_corrections)
                        .trim()
                        .to_owned();
                if original_sentence.is_empty()
                    || model_sentence == linter_sentence
                    || linter_sentence == original_sentence
                {
                    continue;
                }
                let id = format!("disagree-{}", candidates.len() + 1);
                candidates.push(DisagreementCandidate {
                    id: id.clone(),
                    item: AdjudicationPromptItem {
                        id,
                        original_sentence,
                        model_sentence: Some(model_sentence),
                        linter_sentence,
                        linter_source: source.clone(),
                        linter_note: message.clone(),
                    },
                    kind: DisagreementKind::CompetingEdit {
                        correction_index: *corr_index,
                        linter_replacement,
                        source,
                        message,
                    },
                });
            }
            _ => {}
        }
    }

    candidates
}

/// Apply Stage 8 `choice` verdicts to `diff_result`.
///
/// Never silently overwrites the proofreading model's choice:
/// - Trigger 1 (missed error) linter wins are inserted as `optional: true`
///   cards (starting rejected) with `alternative` populated so one click
///   accepts the linter fix.
/// - Trigger 2 (competing edit) linter wins attach `alternative` to the
///   existing card so one click switches between the model and linter edits.
/// - Trigger 2 original wins mark the existing card `optional: true` with an
///   explanatory warning.
pub fn apply_adjudication_verdicts(
    original: &str,
    diff_result: &mut DiffResult,
    candidates: &[DisagreementCandidate],
    answers: &HashMap<String, json::ChoiceAnswer>,
) {
    let mut inserted = Vec::new();

    for candidate in candidates {
        let Some(answer) = answers.get(&candidate.id) else {
            continue;
        };
        match &candidate.kind {
            DisagreementKind::MissedError {
                orig_start,
                orig_end,
                orig,
                linter_replacement,
                category,
                severity,
                source,
                message,
            } => {
                if answer.choice == "linter"
                    && answer.probability_of("linter") >= ADJUDICATION_TWO_WAY_LINTER_THRESHOLD
                {
                    let reason = if message.is_empty() {
                        format!("{source} suggestion preferred by decision model.")
                    } else {
                        format!("{source}: {message}")
                    };
                    inserted.push(Correction {
                        id: format!("adj-{}", inserted.len() + 1),
                        orig_start: *orig_start,
                        orig_end: *orig_end,
                        orig: orig.clone(),
                        replacement: linter_replacement.clone(),
                        category: *category,
                        severity: *severity,
                        explanation: Some(reason.clone()),
                        optional: true,
                        protected: false,
                        protected_reason: None,
                        guard_rejected: false,
                        warnings: Vec::new(),
                        alternative: Some(CorrectionAlternative {
                            replacement: linter_replacement.clone(),
                            source: source.clone(),
                            reason: Some(reason),
                        }),
                    });
                }
            }
            DisagreementKind::CompetingEdit {
                correction_index,
                linter_replacement,
                source,
                message,
            } => {
                let Some(correction) = diff_result.corrections.get_mut(*correction_index) else {
                    continue;
                };
                if answer.choice == "linter"
                    && answer.probability_of("linter") >= ADJUDICATION_THREE_WAY_LINTER_THRESHOLD
                {
                    let reason = if message.is_empty() {
                        Some(format!(
                            "Decision model preferred {source}'s suggestion."
                        ))
                    } else {
                        Some(format!("{source}: {message}"))
                    };
                    correction.alternative = Some(CorrectionAlternative {
                        replacement: linter_replacement.clone(),
                        source: source.clone(),
                        reason,
                    });
                } else if answer.choice == "original"
                    && answer.probability_of("original")
                        >= ADJUDICATION_THREE_WAY_ORIGINAL_THRESHOLD
                {
                    correction.optional = true;
                    let note = "Decision model preferred keeping the original.".to_owned();
                    if !correction.warnings.contains(&note) {
                        correction.warnings.push(note);
                    }
                }
            }
        }
    }

    if !inserted.is_empty() {
        diff_result.corrections.extend(inserted);
        diff_result.corrections.sort_by(|a, b| {
            a.orig_start
                .cmp(&b.orig_start)
                .then_with(|| a.orig_end.cmp(&b.orig_end))
                .then_with(|| a.id.cmp(&b.id))
        });
        diff_result.groups =
            diff::group_corrections_by_sentence(original, &diff_result.corrections);
    }
}

async fn run_adjudication_item(
    provider: &Provider,
    model: &str,
    item: &AdjudicationPromptItem,
    history: &[VoiceHistoryExample],
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<json::ChoiceAnswer, (DecisionFailure, String)> {
    let state = prompts::build_adjudication_state_with_history(item, history);
    let questions = prompts::build_adjudication_questions_with_history(item, !history.is_empty());
    let allowed: &[&str] = if item.model_sentence.is_some() {
        &["original", "model", "linter"]
    } else {
        &["original", "linter"]
    };
    let raw = client::decision(provider, model, &state, questions, timeout, cancel)
        .await
        .map_err(|error| (classify_decision_error(&error), decision_error_message(&error)))?;
    let mut parsed = json::parse_decision_choices(&raw, &[item.id.as_str()], allowed).map_err(
        |message| {
            (
                classify_decision_failure(&message),
                server_error_message(&message),
            )
        },
    )?;
    parsed.remove(&item.id).ok_or_else(|| {
        (
            DecisionFailure::ServerError,
            format!("the decision response is missing an answer for “{}”", item.id),
        )
    })
}

fn build_adjudication_history_query(
    candidate: &DisagreementCandidate,
    corrections: &[Correction],
) -> VoiceHistoryQuery {
    match &candidate.kind {
        DisagreementKind::MissedError {
            orig,
            linter_replacement,
            category,
            ..
        } => VoiceHistoryQuery {
            original_sentence: candidate.item.original_sentence.clone(),
            revised_sentence: candidate.item.linter_sentence.clone(),
            orig_span: orig.clone(),
            replacement_span: linter_replacement.clone(),
            categories: vec![*category],
            ..VoiceHistoryQuery::default()
        },
        DisagreementKind::CompetingEdit {
            correction_index,
            linter_replacement,
            ..
        } => {
            let corr = corrections.get(*correction_index);
            VoiceHistoryQuery {
                original_sentence: candidate.item.original_sentence.clone(),
                revised_sentence: candidate.item.linter_sentence.clone(),
                orig_span: corr.map(|c| c.orig.clone()).unwrap_or_default(),
                replacement_span: linter_replacement.clone(),
                categories: corr.map(|c| vec![c.category]).unwrap_or_default(),
                protected: corr.is_some_and(|c| c.protected),
                guard_rejected: corr.is_some_and(|c| c.guard_rejected),
                optional: corr.is_some_and(|c| c.optional),
            }
        }
    }
}

/// Ask the System One decision model (`choice` question type) to adjudicate
/// Stage 8 disagreements between linters and the proofreading model.
#[allow(clippy::too_many_arguments)]
pub async fn adjudicate_disagreements_detailed<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    dictionary_terms: &[String],
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    adjudicate_disagreements_with_history(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        dictionary_terms,
        &[],
        timeout,
        cancel,
        on_progress,
    )
    .await
}

/// Same as [`adjudicate_disagreements_detailed`], additionally retrieving top
/// similar past author decisions from `voice_history` when non-empty.
#[allow(clippy::too_many_arguments)]
pub async fn adjudicate_disagreements_with_history<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    dictionary_terms: &[String],
    voice_history: &[FeedbackEntry],
    timeout: Duration,
    cancel: &CancellationToken,
    on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    adjudicate_disagreements_with_options(
        provider,
        model,
        original,
        diff_result,
        diagnostics,
        dictionary_terms,
        voice_history,
        crate::settings::ProtectedSpansConfig::default(),
        timeout,
        cancel,
        on_progress,
    )
    .await
}

/// Same as [`adjudicate_disagreements_with_history`], additionally respecting
/// per-category protected-span toggles.
#[allow(clippy::too_many_arguments)]
pub async fn adjudicate_disagreements_with_options<F>(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    dictionary_terms: &[String],
    voice_history: &[FeedbackEntry],
    protected_spans: crate::settings::ProtectedSpansConfig,
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<DecisionCheckOutcome, DecisionCheckFailure>
where
    F: FnMut(u32, u32) + Send,
{
    let candidates = select_disagreements_with_protected(
        original,
        diff_result,
        diagnostics,
        dictionary_terms,
        protected_spans,
    );
    if candidates.is_empty() {
        return Ok(DecisionCheckOutcome {
            checked: 0,
            updated: diff_result.clone(),
        });
    }

    let total = candidates.len() as u32;
    on_progress(0, total);
    let mut answers = HashMap::with_capacity(candidates.len());
    let mut completed = 0u32;

    for candidate in &candidates {
        if cancel.is_cancelled() {
            return Err(DecisionCheckFailure {
                checked: completed,
                kind: None,
                explanation: "Cancelled.".to_owned(),
                message: String::new(),
            });
        }
        let retrieved = if voice_history.is_empty() {
            Vec::new()
        } else {
            let query = build_adjudication_history_query(candidate, &diff_result.corrections);
            feedback::retrieve_similar_examples(
                &query,
                voice_history,
                DEFAULT_VOICE_HISTORY_EXAMPLES,
            )
        };
        let answer = run_adjudication_item(
            provider,
            model,
            &candidate.item,
            &retrieved,
            timeout,
            cancel,
        )
        .await
        .map_err(|(kind, message)| {
            if cancel.is_cancelled() {
                DecisionCheckFailure {
                    checked: completed,
                    kind: None,
                    explanation: "Cancelled.".to_owned(),
                    message: String::new(),
                }
            } else {
                DecisionCheckFailure {
                    checked: completed,
                    kind: Some(kind),
                    explanation: kind.explanation().to_owned(),
                    message,
                }
            }
        })?;
        answers.insert(candidate.id.clone(), answer);
        completed += 1;
        on_progress(completed, total);
    }

    let mut updated = diff_result.clone();
    apply_adjudication_verdicts(original, &mut updated, &candidates, &answers);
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
            optional: false,
            protected: false,
            protected_reason: None,
            guard_rejected: false,
            warnings: Vec::new(),
            alternative: None,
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
    fn decision_items_use_original_and_changed_sentence_group_context() {
        let original = "This is teh best. It is very good.";
        let corrected = "This is the best. It is good.";
        let diagnostics = vec![diagnostic(
            DiagnosticSource::Harper,
            8,
            11,
            Category::Spelling,
        )];
        let result = diff::diff_corrections(original, corrected, &diagnostics);
        let items = build_decision_items(original, &result.corrections, &diagnostics);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].id, "sent-2");
        assert_eq!(items[0].original_sentence, "It is very good.");
        assert_eq!(items[0].changed_sentence, "It is good.");
    }

    #[test]
    fn harper_spelling_and_grammar_are_never_eligible_but_vale_and_style_are() {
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
        let ids: Vec<String> = select_decision_indices(&corrections, &diagnostics)
            .into_iter()
            .map(|index| corrections[index].id.clone())
            .collect();
        assert!(!ids.contains(&"harper-spelling".to_owned()));
        assert!(!ids.contains(&"harper-grammar".to_owned()));
        assert!(ids.contains(&"harper-style".to_owned()));
        assert!(ids.contains(&"vale-spelling".to_owned()));
        assert!(ids.contains(&"vale-grammar".to_owned()));
    }

    #[test]
    fn excluded_categories_whitespace_typography_and_typo_fixes_are_never_checked() {
        let mut protected_corr = correction("protected", 13, 16, "cat", "feline");
        protected_corr.protected = true;
        let mut guard_corr = correction("guard", 13, 16, "cat", "feline");
        guard_corr.guard_rejected = true;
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
            protected_corr,
            guard_corr,
            correction("word-change", 13, 16, "cat", "canine"),
            correction("phrase", 13, 16, "cat", "feline animal"),
        ];
        let ids: Vec<String> = select_decision_indices(&corrections, &[])
            .into_iter()
            .map(|index| corrections[index].id.clone())
            .collect();
        assert_eq!(ids, vec!["phrase", "word-change"]);
    }

    #[test]
    fn selection_prioritises_deletions_then_insertions_then_longest_changes_without_cap() {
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
        let selected = select_decision_indices(&corrections, &[]);
        assert_eq!(selected.len(), corrections.len());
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
            selected
                .iter()
                .any(|index| corrections[*index].id == "bulk-44")
        );
    }

    #[test]
    fn threshold_marks_optional_only_for_confident_meaning_change_yeses() {
        let mut corrections = vec![
            correction("low", 0, 1, "a b c", "d e f"),
            correction("just-below", 0, 1, "a b c", "d e f"),
            correction("at-threshold", 0, 1, "a b c", "d e f"),
            correction("high", 0, 1, "a b c", "d e f"),
        ];
        let answers = HashMap::from([
            ("low".to_owned(), 0.25),
            ("just-below".to_owned(), 0.59),
            ("at-threshold".to_owned(), 0.60),
            ("high".to_owned(), 0.92),
        ]);
        apply_decision_answers(&mut corrections, &answers);
        assert!(!corrections[0].optional);
        assert!(!corrections[1].optional);
        assert!(corrections[2].optional);
        assert!(corrections[3].optional);
        assert!(!should_mark_optional(0.599));
        assert!(should_mark_optional(0.60));
    }

    #[test]
    fn substantive_net_deletions_sort_with_deletion_priority() {
        let corrections = vec![
            correction("replacement", 0, 1, "alpha beta", "gamma delta"),
            correction("insertion", 0, 1, "", "extra words"),
            correction("sub-del", 0, 1, "or invested time", ", humour"),
        ];
        let ids: Vec<String> = select_decision_indices(&corrections, &[])
            .into_iter()
            .map(|index| corrections[index].id.clone())
            .collect();
        assert_eq!(ids, vec!["sub-del", "insertion", "replacement"]);
    }

    #[test]
    fn check_optional_corrections_sends_calibrated_single_item_requests_and_reports_progress() {
        let original = "Alpha beta gamma. Delta epsilon zeta.";
        let corrections = vec![
            correction("hunk-1", 0, 16, "Alpha beta gamma", ""),
            correction("hunk-2", 18, 36, "Delta epsilon zeta", "One two three"),
            correction_with_category("period", 36, 37, ".", "!", Category::Punctuation),
        ];
        let diff_result = DiffResult {
            groups: diff::group_corrections_by_sentence(original, &corrections),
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
            let questions = body["questions"].as_object().unwrap();
            assert_eq!(questions.len(), 1);
            let id = changes[0]["id"].as_str().unwrap();
            assert_eq!(questions[id]["type"], "noul");
            assert_eq!(
                questions[id]["instructions"],
                prompts::decision_instructions(id)
            );
            // Confident yes (0.85) on sent-1 flags meaning change; low (0.20)
            // on sent-2 keeps it pending.
            let score = if id == "sent-1" { 0.85 } else { 0.20 };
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
    fn check_optional_corrections_falls_back_to_single_item_when_batch_is_rejected() {
        let original = "Alpha beta gamma. Delta epsilon zeta.";
        let corrections = vec![
            correction("hunk-1", 0, 16, "Alpha beta gamma", ""),
            correction("hunk-2", 18, 36, "Delta epsilon zeta", "One two three"),
        ];
        let diff_result = DiffResult {
            groups: diff::group_corrections_by_sentence(original, &corrections),
            corrections,
            added_words: 3,
            removed_words: 6,
        };
        let server = MockServer::start(|request| {
            let body = request.json();
            let questions = body["questions"].as_object().unwrap();
            if questions.len() > 1 {
                return MockResponse::json(
                    200,
                    r#"{"type":"error","error":"max_length_exceeded","message":"Batch too large."}"#,
                );
            }
            let id = questions.keys().next().unwrap();
            let score = if id == "sent-1" { 0.85 } else { 0.15 };
            MockResponse::json(
                200,
                &format!(
                    r#"{{"model":"d1","answers":{{"{id}":{{"type":"noul","noul":{score}}}}}}}"#
                ),
            )
        });
        let provider = Provider {
            id: "decision".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut progress = Vec::new();
        let outcome = tauri::async_runtime::block_on(check_optional_corrections_with_batch_size(
            &provider,
            "d1",
            original,
            &diff_result,
            &[],
            &[],
            Duration::from_secs(2),
            6,
            &CancellationToken::new(),
            |completed, total| progress.push((completed, total)),
        ))
        .unwrap();
        assert_eq!(progress, vec![(0, 2), (1, 2), (2, 2)]);
        assert!(outcome.updated.corrections[0].optional);
        assert!(!outcome.updated.corrections[1].optional);
        // 1 rejected batch + 2 single-item fallbacks.
        assert_eq!(server.requests().len(), 3);
    }

    #[test]
    fn check_optional_corrections_can_be_cancelled_between_items() {
        let sentences: Vec<String> = (1..=3).map(|i| format!("Alpha beta{i} gamma.")).collect();
        let original = sentences.join(" ");
        let corrected = (1..=3)
            .map(|i| format!("One two{i} three."))
            .collect::<Vec<_>>()
            .join(" ");
        let diff_result = diff::diff_corrections(&original, &corrected, &[]);
        let server = MockServer::start(|request| {
            let body = request.json();
            let questions = body["questions"].as_object().unwrap();
            let mut answers = serde_json::Map::new();
            for id in questions.keys() {
                answers.insert(id.clone(), json!({"type": "noul", "noul": 0.1}));
            }
            MockResponse::json(
                200,
                &json!({"model": "d1", "answers": answers}).to_string(),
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
            &original,
            &diff_result,
            &[],
            Duration::from_secs(2),
            &cancel,
            |completed, total| {
                progress.push((completed, total));
                if completed == DECISION_BATCH_SIZE as u32 {
                    cancel_after_first.cancel();
                }
            },
        ));
        assert_eq!(result, Err("Cancelled.".to_owned()));
        assert_eq!(progress, vec![(0, 3), (1, 3)]);
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn main_model_fallback_checks_only_large_rewrites_and_flags_confident_yeses() {
        use crate::llm::mock_server::{sse_delta, sse_done};

        // Sentence 1: tiny 1-word swap in a long sentence (not a large rewrite -> skipped).
        // Sentence 2: 4-word rewrite (large rewrite -> checked by main-model critic).
        let original = "The quiet little village rested gently below the misty green hills all winter long. The committee rejected the whole proposal outright.";
        let corrected = "The calm little village rested gently below the misty green hills all winter long. The committee enthusiastically endorsed the plan.";
        let diff_result = diff::diff_corrections(original, corrected, &[]);
        assert_eq!(diff_result.groups.len(), 2);

        let server = MockServer::start(|request| {
            assert_eq!(request.path, "/v1/chat/completions");
            let body = request.json();
            assert_eq!(body["temperature"], 0.0);
            let user = body["messages"][1]["content"].as_str().unwrap();
            assert!(!user.contains("sent-1"), "small edit should be skipped: {user}");
            assert!(user.contains("sent-2"), "large rewrite should be sent: {user}");
            MockResponse::Sse {
                chunks: vec![
                    sse_delta(r#"{"items":[{"id":"sent-2","changesMeaning":true,"confidence":"high"}]}"#),
                    sse_done(),
                ],
                delay_ms: 0,
            }
        });
        let provider = Provider {
            id: "main".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let outcome = tauri::async_runtime::block_on(check_large_rewrites_with_main_model(
            &provider,
            "qwen",
            original,
            &diff_result,
            &[],
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert_eq!(outcome.checked, 1);
        assert_eq!(server.requests().len(), 1);
        // sent-1's edit stayed untouched; sent-2's edits were flagged optional.
        let sent1_ids: std::collections::HashSet<&str> = diff_result.groups[0]
            .correction_ids
            .iter()
            .map(String::as_str)
            .collect();
        for c in &outcome.updated.corrections {
            if sent1_ids.contains(c.id.as_str()) {
                assert!(!c.optional, "sent-1 should not be flagged: {c:?}");
            } else {
                assert!(c.optional, "sent-2 should be flagged optional: {c:?}");
            }
        }
    }

    #[test]
    fn check_optional_corrections_returns_errors_for_http_and_payload_failures() {
        let original = "It is very good.";
        let corrected = "It is good.";
        let diff_result =
            diff::diff_corrections(original, corrected, &[]);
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
            diff::diff_corrections(original, corrected, &[]);
        let server = MockServer::start(|request| {
            let body = request.json();
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            assert_eq!(state["changes"].as_array().unwrap().len(), 1);
            MockResponse::json(
                200,
                r#"{
                    "model":"different-served-model",
                    "answers":{"sent-1":{"type":"noul","noul":0.85,"confidence":0.8}},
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
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert_eq!(outcome.checked, 1);
        assert!(outcome.updated.corrections[0].optional);
    }

    #[test]
    fn select_disagreements_detects_missed_errors_and_competing_edits_and_respects_dictionary() {
        let original = "We will meat at noon. This is a sentincel. I had Obatzda.";
        let corrected = "We will meat at noon. This is a sentinel. I had Obatzda.";
        let diagnostics = vec![
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 8,
                end: 12,
                category: Category::Grammar,
                message: "Did you mean `meet`?".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "meet".to_owned(),
                    replacement: "meet".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 32,
                end: 41,
                category: Category::Spelling,
                message: "Did you mean `sentence`?".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "sentence".to_owned(),
                    replacement: "sentence".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 49,
                end: 56,
                category: Category::Spelling,
                message: "Unknown word.".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "Obtuse".to_owned(),
                    replacement: "Obtuse".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
        ];

        let diff_result = diff::diff_corrections(original, corrected, &diagnostics);
        let candidates = select_disagreements(
            original,
            &diff_result,
            &diagnostics,
            &["Obatzda".to_owned()],
        );
        assert_eq!(candidates.len(), 2, "{candidates:?}");
        assert!(matches!(
            candidates[0].kind,
            DisagreementKind::MissedError {
                ref orig,
                ref linter_replacement,
                ..
            } if orig == "meat" && linter_replacement == "meet"
        ));
        assert!(candidates[0].item.model_sentence.is_none());
        assert_eq!(candidates[0].item.original_sentence, "We will meat at noon.");
        assert_eq!(candidates[0].item.linter_sentence, "We will meet at noon.");

        assert!(matches!(
            candidates[1].kind,
            DisagreementKind::CompetingEdit {
                ref linter_replacement,
                ..
            } if linter_replacement == "sentence"
        ));
        assert_eq!(
            candidates[1].item.model_sentence.as_deref(),
            Some("This is a sentinel.")
        );
        assert_eq!(candidates[1].item.linter_sentence, "This is a sentence.");
    }

    #[test]
    fn select_disagreements_skips_agreements_style_rules_and_protected_spans() {
        let original = "\"The color palette feels bold,\" she said at https://example.com/teh. This is teh best.";
        let corrected = "\"The color palette feels bold,\" she said at https://example.com/teh. This is the best.";
        let color_start = original.find("color").unwrap();
        let url_teh_start = original.find("teh.").unwrap();
        let prose_teh_start = original.rfind("teh").unwrap();
        let this_start = original.find("This").unwrap();
        let diagnostics = vec![
            // Inside direct quotation -> protected, skipped.
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: color_start,
                end: color_start + 5,
                category: Category::Spelling,
                message: "Use UK spelling.".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "colour".to_owned(),
                    replacement: "colour".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            // Inside URL -> protected, skipped.
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: url_teh_start,
                end: url_teh_start + 3,
                category: Category::Spelling,
                message: "Typo.".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "the".to_owned(),
                    replacement: "the".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            // Model already agreed with Harper ("the" == "the") -> skipped.
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: prose_teh_start,
                end: prose_teh_start + 3,
                category: Category::Spelling,
                message: "Typo.".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "the".to_owned(),
                    replacement: "the".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            // Style diagnostic -> skipped.
            Diagnostic {
                source: DiagnosticSource::Vale,
                start: this_start,
                end: this_start + 4,
                category: Category::Style,
                message: "Style suggestion.".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "That".to_owned(),
                    replacement: "That".to_owned(),
                }],
                severity: Severity::Suggestion,
                rule: None,
            },
        ];
        let diff_result = diff::diff_corrections(original, corrected, &diagnostics);
        let candidates = select_disagreements(original, &diff_result, &diagnostics, &[]);
        assert!(candidates.is_empty(), "{candidates:?}");
    }

    #[test]
    fn adjudicate_disagreements_surfaces_alternatives_without_silently_overwriting_model() {
        let original = "We will meat at noon. This is a sentincel.";
        let corrected = "We will meat at noon. This is a sentinel.";
        let diagnostics = vec![
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 8,
                end: 12,
                category: Category::Grammar,
                message: "Did you mean `meet`?".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "meet".to_owned(),
                    replacement: "meet".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
            Diagnostic {
                source: DiagnosticSource::Harper,
                start: 32,
                end: 41,
                category: Category::Spelling,
                message: "Did you mean `sentence`?".to_owned(),
                suggestions: vec![crate::lint::DiagnosticSuggestion {
                    label: "sentence".to_owned(),
                    replacement: "sentence".to_owned(),
                }],
                severity: Severity::Warning,
                rule: None,
            },
        ];
        let diff_result = diff::diff_corrections(original, corrected, &diagnostics);
        let server = MockServer::start(|request| {
            let body = request.json();
            let questions = body["questions"].as_object().unwrap();
            let (id, q) = questions.iter().next().unwrap();
            assert_eq!(q["type"], "choice");
            if id == "disagree-1" {
                assert!(q["criteria"].get("model").is_none());
                MockResponse::json(
                    200,
                    r#"{"model":"d3-mini","answers":{"disagree-1":{"type":"choice","choice":"linter","probabilities":{"original":0.04,"linter":0.96}}}}"#,
                )
            } else {
                assert!(q["criteria"].get("model").is_some());
                MockResponse::json(
                    200,
                    r#"{"model":"d3-mini","answers":{"disagree-2":{"type":"choice","choice":"linter","probabilities":{"original":0.10,"model":0.25,"linter":0.65}}}}"#,
                )
            }
        });
        let provider = Provider {
            id: "flm".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let mut progress = Vec::new();
        let outcome = tauri::async_runtime::block_on(adjudicate_disagreements_detailed(
            &provider,
            "d3:mini",
            original,
            &diff_result,
            &diagnostics,
            &[],
            Duration::from_secs(2),
            &CancellationToken::new(),
            |done, total| progress.push((done, total)),
        ))
        .unwrap();

        assert_eq!(outcome.checked, 2);
        assert_eq!(progress, vec![(0, 2), (1, 2), (2, 2)]);
        assert_eq!(outcome.updated.corrections.len(), 2);

        // Trigger 1 inserted as optional (starts rejected) with Harper alternative.
        let missed = &outcome.updated.corrections[0];
        assert_eq!(missed.orig, "meat");
        assert_eq!(missed.replacement, "meet");
        assert!(missed.optional);
        assert_eq!(
            missed.alternative.as_ref().map(|a| a.replacement.as_str()),
            Some("meet")
        );

        // Trigger 2 keeps Gemma's "sentinel" and surfaces "sentence" as alternative.
        let competing = &outcome.updated.corrections[1];
        assert_eq!(competing.orig, "sentincel");
        assert_eq!(competing.replacement, "sentinel");
        assert!(!competing.optional);
        assert_eq!(
            competing
                .alternative
                .as_ref()
                .map(|a| (a.source.as_str(), a.replacement.as_str())),
            Some(("Harper", "sentence"))
        );

        // Sentence groups were rebuilt cleanly for both cards.
        assert_eq!(outcome.updated.groups.len(), 2);
    }

    #[test]
    fn voice_history_injects_similar_past_decisions_into_systemone_state() {
        let history = vec![FeedbackEntry {
            timestamp: "2026-12-31T00:00:00Z".to_owned(),
            action: feedback::FeedbackAction::Reject,
            original_sentence: "That fucking meeting dragged on forever.".to_owned(),
            revised_sentence: "That dreadful meeting dragged on forever.".to_owned(),
            orig_span: "fucking".to_owned(),
            replacement_span: "dreadful".to_owned(),
            categories: vec![Category::Style],
            severity: CorrectionSeverity::Low,
            optional: false,
            protected: false,
            protected_reason: None,
            guard_rejected: false,
            warnings: Vec::new(),
            provider: "flm".to_owned(),
            model: "gemma".to_owned(),
            prompt_version: feedback::PROMPT_VERSION.to_owned(),
        }];
        let original = "This fucking build failed again.";
        let corrected = "This awful build failed again.";
        let diff_result = diff::diff_corrections(original, corrected, &[]);
        let server = MockServer::start(|request| {
            let body = request.json();
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            let past = state["authorHistory"].as_array().expect("authorHistory");
            assert_eq!(past.len(), 1);
            assert_eq!(past[0]["authorChoice"], "rejected");
            assert_eq!(past[0]["origSpan"], "fucking");
            let q = body["questions"]["sent-1"]["instructions"].as_str().unwrap();
            assert!(q.contains("authorHistory"), "{q}");
            MockResponse::json(
                200,
                r#"{"model":"d3-mini","answers":{"sent-1":{"type":"noul","noul":0.84}}}"#,
            )
        });
        let provider = Provider {
            id: "flm".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let outcome = tauri::async_runtime::block_on(check_optional_corrections_with_history(
            &provider,
            "d3:mini",
            original,
            &diff_result,
            &[],
            &history,
            Duration::from_secs(2),
            &CancellationToken::new(),
            |_, _| {},
        ))
        .unwrap();
        assert_eq!(outcome.checked, 1);
        assert!(outcome.updated.corrections[0].optional);
    }
}
