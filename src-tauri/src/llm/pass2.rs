//! Stage 10 Pass 2: high-signal sentence-scoped targeted verification pass.
//!
//! Runs only in `Thorough` depth after Pass 1 + Stage 5 guards + Stage E
//! verification + optional `d3:mini` meaning-change checks. Only `SentenceGroup`s
//! flagged by verified high-signal issues (Stage 5 guard rejection, substantive
//! multi-word deletion warning, or decision-model meaning-change flag) are sent
//! to the proofreading model with capped `<before>`/`<after>` read-only context.
//! Every untouched sentence remains byte-identical to Pass 1.

use std::collections::HashMap;
use std::time::Duration;

use crate::diff::{Correction, DiffResult};
use crate::offsets::utf16_to_byte;
use crate::settings::{Provider, Settings};

use super::chunk;
use super::client::{self, CancellationToken, LlmError};
use super::prompts;

const PASS2_CONTEXT_WORDS: usize = 80;
const PASS2_CONTEXT_SENTENCES: usize = 2;
const PASS2_MAX_LENGTH_DRIFT: f64 = 0.40;

/// One flagged sentence group selected for Pass 2 targeted auditing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass2Target {
    pub group_id: String,
    pub orig_start_byte: usize,
    pub orig_end_byte: usize,
    pub original_sentence: String,
    pub draft_sentence: String,
    pub before_context: Option<String>,
    pub after_context: Option<String>,
    pub notes: Vec<String>,
}

/// Outcome of running Pass 2 targeted sentence repairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass2Outcome {
    /// Final spliced text incorporating accepted Pass 2 sentence repairs and
    /// all non-overlapping Pass 1 hunks.
    pub corrected: String,
    /// Number of flagged sentence groups sent to the model.
    pub audited_count: usize,
    /// Number of audited sentence groups whose reply was accepted and spliced.
    pub repaired_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pass2Failure {
    Cancelled,
    Error(String),
}

fn is_substantive_deletion_warning(warning: &str) -> bool {
    warning.contains("Drops substantive words")
}

/// Select sentence groups from `pass1_diff` that warrant a Pass 2 second look:
///
/// 1. Stage 5 guard rejections (`guard_rejected == true`: introduced repeated
///    word, dropped paragraph break, or new substantive Stage E finding),
/// 2. Substantive multi-word deletion warnings (`Drops substantive words`),
/// 3. Decision-model meaning-change flags (`optional == true`, excluding
///    Stage 8 missed-linter insertions that have no Pass 1 model edit to audit).
///
/// Protected-only edits are NOT selected because Stage 5 already reverts them
/// cleanly without needing an LLM call.
pub fn select_pass2_targets(original: &str, pass1_diff: &DiffResult) -> Vec<Pass2Target> {
    let by_id: HashMap<&str, &Correction> = pass1_diff
        .corrections
        .iter()
        .map(|correction| (correction.id.as_str(), correction))
        .collect();

    let mut targets = Vec::new();
    for group in &pass1_diff.groups {
        let mut notes = Vec::new();
        for id in &group.correction_ids {
            let Some(correction) = by_id.get(id.as_str()) else {
                continue;
            };
            if correction.guard_rejected {
                let detail = if correction.warnings.is_empty() {
                    "safety check".to_owned()
                } else {
                    correction.warnings.join("; ")
                };
                notes.push(format!(
                    "First-pass edit {:?} -> {:?} failed a safety check ({detail}); repair cleanly or revert.",
                    correction.orig, correction.replacement
                ));
            } else if correction.optional {
                notes.push(format!(
                    "First-pass edit {:?} -> {:?} was flagged as possibly changing meaning; verify or revert.",
                    correction.orig, correction.replacement
                ));
            } else if let Some(warning) = correction
                .warnings
                .iter()
                .find(|warning| is_substantive_deletion_warning(warning))
            {
                notes.push(format!(
                    "First-pass edit {:?} -> {:?} dropped substantive words ({warning}); preserve the author's meaning.",
                    correction.orig, correction.replacement
                ));
            }
        }
        if notes.is_empty() {
            continue;
        }

        let group_start = utf16_to_byte(original, group.orig_start);
        let group_end = utf16_to_byte(original, group.orig_end);
        if group_start >= group_end || group_end > original.len() {
            continue;
        }

        // Reconstruct the raw Pass 1 draft for this sentence group so the
        // auditor can inspect what Pass 1 tried alongside the failure notes.
        let mut draft_sentence = String::new();
        let mut cursor = group_start;
        for id in &group.correction_ids {
            let Some(correction) = by_id.get(id.as_str()) else {
                continue;
            };
            let start = utf16_to_byte(original, correction.orig_start);
            let end = utf16_to_byte(original, correction.orig_end);
            if start < cursor || end < start || end > group_end {
                continue;
            }
            draft_sentence.push_str(&original[cursor..start]);
            draft_sentence.push_str(&correction.replacement);
            cursor = end;
        }
        if cursor <= group_end {
            draft_sentence.push_str(&original[cursor..group_end]);
        }

        let before_context = Some(chunk::cap_before_context(
            &original[..group_start],
            PASS2_CONTEXT_WORDS,
            PASS2_CONTEXT_SENTENCES,
        ))
        .filter(|s| !s.is_empty());
        let after_context = Some(chunk::cap_after_context(
            &original[group_end..],
            PASS2_CONTEXT_WORDS,
            PASS2_CONTEXT_SENTENCES,
        ))
        .filter(|s| !s.is_empty());

        targets.push(Pass2Target {
            group_id: group.id.clone(),
            orig_start_byte: group_start,
            orig_end_byte: group_end,
            original_sentence: group.orig.clone(),
            draft_sentence,
            before_context,
            after_context,
            notes,
        });
    }

    targets
}

/// Basic sanity check before splicing a Pass 2 sentence reply back into the
/// document.
pub fn accept_pass2_reply(original_sentence: &str, reply: &str) -> bool {
    let trimmed = reply.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains("\n\n") && !original_sentence.contains("\n\n") {
        return false;
    }
    let orig_len = original_sentence.chars().count();
    if orig_len == 0 {
        return true;
    }
    let reply_len = trimmed.chars().count();
    let drift = (reply_len as f64 - orig_len as f64).abs() / orig_len as f64;
    drift <= PASS2_MAX_LENGTH_DRIFT
}

/// Splice accepted Pass 2 sentence repairs and all non-overlapping non-rejected
/// Pass 1 hunks over `original` in a single forward pass.
///
/// Untouched sentences and all paragraph/whitespace separators outside the
/// edited spans remain byte-identical to Pass 1.
pub fn splice_pass2_repairs(
    original: &str,
    pass1_diff: &DiffResult,
    repairs: &[(usize, usize, String)],
) -> String {
    let mut edits: Vec<(usize, usize, String)> = repairs.to_vec();
    for correction in &pass1_diff.corrections {
        if correction.protected || correction.guard_rejected || correction.optional {
            continue;
        }
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        let overlaps_repair = repairs.iter().any(|&(r_start, r_end, _)| {
            (start < r_end && r_start < end)
                || (start == end && r_start <= start && start <= r_end)
        });
        if !overlaps_repair {
            edits.push((start, end, correction.replacement.clone()));
        }
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));

    let mut out = String::with_capacity(original.len());
    let mut cursor = 0usize;
    for (start, end, replacement) in edits {
        if start < cursor || end < start || end > original.len() {
            continue;
        }
        out.push_str(&original[cursor..start]);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(&original[cursor..]);
    out
}

/// Run Pass 2 targeted auditing over `targets` at temperature `0.0`
/// (`reasoning_effort: "none"`). Reports per-target progress (`1..=N`) via
/// `on_progress` and stops cleanly on cancellation.
#[allow(clippy::too_many_arguments)]
pub async fn run_pass2_repairs<F>(
    provider: &Provider,
    model: &str,
    settings: &Settings,
    original: &str,
    pass1_diff: &DiffResult,
    targets: &[Pass2Target],
    timeout: Duration,
    cancel: &CancellationToken,
    mut on_progress: F,
) -> Result<Pass2Outcome, Pass2Failure>
where
    F: FnMut(u32, u32) + Send,
{
    let total = targets.len() as u32;
    let mut repairs: Vec<(usize, usize, String)> = Vec::new();

    for (index, target) in targets.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(Pass2Failure::Cancelled);
        }
        on_progress((index + 1) as u32, total);

        let has_neighbours = target.before_context.is_some() || target.after_context.is_some();
        let system_prompt =
            prompts::build_pass2_auditor_system_prompt(&settings.context, has_neighbours);
        let user_message = prompts::build_pass2_auditor_user_message(
            &target.original_sentence,
            &target.draft_sentence,
            target.before_context.as_deref(),
            target.after_context.as_deref(),
            &target.notes,
        );

        let outcome = client::stream_chat(
            provider,
            model,
            &system_prompt,
            &user_message,
            prompts::PROOFREAD_TEMPERATURE,
            timeout,
            cancel,
            |_| {},
        )
        .await;

        match outcome {
            Err(LlmError::Cancelled) => return Err(Pass2Failure::Cancelled),
            Err(error) => return Err(Pass2Failure::Error(error.to_string())),
            Ok(stream_outcome) => {
                let candidate = stream_outcome.cleanup.text.trim();
                if accept_pass2_reply(&target.original_sentence, candidate) {
                    repairs.push((
                        target.orig_start_byte,
                        target.orig_end_byte,
                        candidate.to_owned(),
                    ));
                }
            }
        }
    }

    let repaired_count = repairs.len();
    let corrected = splice_pass2_repairs(original, pass1_diff, &repairs);
    Ok(Pass2Outcome {
        corrected,
        audited_count: targets.len(),
        repaired_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::diff_corrections;
    use crate::llm::mock_server::{MockResponse, MockServer, sse_delta, sse_done};

    #[test]
    fn select_targets_picks_only_high_signal_groups_and_skips_protected_or_clean() {
        let original = concat!(
            "First clean sentence with teh typo.\n\n",
            "He said \"color\" and also wrote like simply, as I said.\n\n",
            "Third clean sentence stays untouched."
        );
        // Simulate Pass 1 fixing `teh` -> `the`, touching `"color"` -> `"colour"` (protected),
        // and introducing `as, as` (guard_rejected).
        let corrected = concat!(
            "First clean sentence with the typo.\n\n",
            "He said \"colour\" and also wrote as, as I said.\n\n",
            "Third clean sentence stays untouched."
        );
        let diff = diff_corrections(original, corrected, &[]);
        let targets = select_pass2_targets(original, &diff);
        assert_eq!(targets.len(), 1, "{targets:?}");
        assert!(targets[0].original_sentence.contains("like simply"));
        assert!(targets[0].draft_sentence.contains("as, as"));
        assert!(targets[0].before_context.as_deref().unwrap().contains("First clean"));
        assert!(targets[0].after_context.as_deref().unwrap().contains("Third clean"));
        assert!(
            targets[0].notes.iter().any(|n| n.contains("failed a safety check")),
            "{:?}",
            targets[0].notes
        );
    }

    #[test]
    fn select_targets_ignores_protected_only_sentence() {
        let original = "The reviewer wrote, \"The color palette feels bold,\" before leaving.";
        let corrected = "The reviewer wrote, \"The colour palette feels bold,\" before leaving.";
        let diff = diff_corrections(original, corrected, &[]);
        assert!(diff.corrections.iter().all(|c| c.protected));
        assert!(select_pass2_targets(original, &diff).is_empty());
    }

    #[test]
    fn select_targets_includes_substantive_deletion_and_optional_flags() {
        let original = "You expect skill or invested time, humor, an escape. She rarely complained.";
        let corrected = "You expect skill, humour, or an escape. She always complained.";
        let mut diff = diff_corrections(original, corrected, &[]);
        // Mark the second sentence's hunk optional as if d3:mini flagged `rarely -> always`.
        for c in &mut diff.corrections {
            if c.orig == "rarely" {
                c.optional = true;
            }
        }
        let targets = select_pass2_targets(original, &diff);
        assert_eq!(targets.len(), 2, "{targets:?}");
        assert!(
            targets[0]
                .notes
                .iter()
                .any(|n| n.contains("dropped substantive words"))
        );
        assert!(
            targets[1]
                .notes
                .iter()
                .any(|n| n.contains("possibly changing meaning"))
        );
    }

    #[test]
    fn splice_repairs_preserves_untouched_sentences_and_paragraph_breaks_with_unicode() {
        let original = "Café teh first.\n\n  😀 Second like simply, as I said.\n\nThird teh end.\n";
        let pass1 = "Café the first.\n\n  😀 Second as, as I said.\n\nThird the end.\n";
        let diff = diff_corrections(original, pass1, &[]);
        let targets = select_pass2_targets(original, &diff);
        assert_eq!(targets.len(), 1);
        let spliced = splice_pass2_repairs(
            original,
            &diff,
            &[(
                targets[0].orig_start_byte,
                targets[0].orig_end_byte,
                "😀 Second, simply, like I said.".to_owned(),
            )],
        );
        assert_eq!(
            spliced,
            "Café the first.\n\n  😀 Second, simply, like I said.\n\nThird the end.\n"
        );
    }

    #[test]
    fn accept_pass2_reply_rejects_empty_blank_lines_and_extreme_length_drift() {
        assert!(!accept_pass2_reply("Hello world.", ""));
        assert!(!accept_pass2_reply("Hello world.", "   "));
        assert!(!accept_pass2_reply("Hello world.", "Hello.\n\nWorld."));
        assert!(accept_pass2_reply("Hello.\n\nWorld.", "Hello!\n\nWorld!"));
        assert!(!accept_pass2_reply(
            "Short sentence here.",
            "This is a wildly expanded paragraph that completely replaces the short sentence with way too many words."
        ));
        assert!(accept_pass2_reply("We will meat at noon.", "We will meet at noon."));
    }

    #[test]
    fn run_pass2_repairs_calls_auditor_and_splices_reply() {
        let server = MockServer::start(|request| {
            let body = request.json();
            assert_eq!(body["temperature"], 0.0);
            assert_eq!(body["reasoning_effort"], "none");
            let user_msg = body["messages"][1]["content"].as_str().unwrap();
            assert!(user_msg.contains("<original>"));
            assert!(user_msg.contains("<draft>"));
            assert!(user_msg.contains("<notes>"));
            MockResponse::Sse {
                chunks: vec![
                    sse_delta("You expect skill or invested time, humour, an escape."),
                    sse_done(),
                ],
                delay_ms: 0,
            }
        });

        let provider = Provider {
            id: "mock".to_owned(),
            base_url: server.url(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let original = "First teh line.\n\nYou expect skill or invested time, humor, an escape.";
        let pass1 = "First the line.\n\nYou expect skill, humour, or an escape.";
        let diff = diff_corrections(original, pass1, &[]);
        let targets = select_pass2_targets(original, &diff);
        assert_eq!(targets.len(), 1);

        let mut progress = Vec::new();
        let outcome = tauri::async_runtime::block_on(run_pass2_repairs(
            &provider,
            "gemma",
            &settings,
            original,
            &diff,
            &targets,
            Duration::from_secs(5),
            &CancellationToken::new(),
            |idx, total| progress.push((idx, total)),
        ))
        .unwrap();

        assert_eq!(progress, vec![(1, 1)]);
        assert_eq!(outcome.audited_count, 1);
        assert_eq!(outcome.repaired_count, 1);
        assert_eq!(
            outcome.corrected,
            "First the line.\n\nYou expect skill or invested time, humour, an escape."
        );
    }

    #[test]
    fn run_pass2_repairs_stops_immediately_when_cancelled() {
        let provider = Provider {
            id: "mock".to_owned(),
            base_url: "http://127.0.0.1:9".to_owned(),
            bearer_token: None,
        };
        let settings = Settings::default();
        let original = "You expect skill or invested time, humor, an escape.";
        let pass1 = "You expect skill, humour, or an escape.";
        let diff = diff_corrections(original, pass1, &[]);
        let targets = select_pass2_targets(original, &diff);
        assert_eq!(targets.len(), 1);

        let cancel = CancellationToken::new();
        cancel.cancel();
        let err = tauri::async_runtime::block_on(run_pass2_repairs(
            &provider,
            "gemma",
            &settings,
            original,
            &diff,
            &targets,
            Duration::from_secs(5),
            &cancel,
            |_, _| {},
        ))
        .unwrap_err();
        assert_eq!(err, Pass2Failure::Cancelled);
    }
}
