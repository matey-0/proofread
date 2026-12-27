//! Optional decision-model check for LLM corrections.
//!
//! After the diff is shown, each eligible correction is sent to a
//! FastFlowLM-style decision endpoint together with its original and changed
//! sentence. Changes backed by a Harper spelling or grammar finding are never
//! sent and can never be auto-rejected.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use crate::analysis::stats::sentence_spans;
use crate::diff::{self, Correction, DiffResult};
use crate::lint::Diagnostic;
use crate::offsets::utf16_to_byte;
use crate::settings::Provider;

use super::client::{self, CancellationToken};
use super::json;
use super::prompts::{self, DecisionPromptItem};

/// A change scoring below this probability that it is required is marked
/// optional and starts rejected.
pub const DECISION_THRESHOLD: f64 = 0.5;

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

/// Build the sentence-context items for corrections eligible for the optional
/// decision check. Harper spelling/grammar-backed changes are excluded.
pub fn build_decision_items(
    original: &str,
    corrections: &[Correction],
    diagnostics: &[Diagnostic],
) -> Vec<DecisionPromptItem> {
    let sentences = sentence_spans(original);
    corrections
        .iter()
        .filter(|correction| {
            !correction.needs_review
                && !diff::backed_by_harper_spelling_or_grammar(correction, diagnostics)
        })
        .map(|correction| {
            let range = overlapping_sentence_range(original, correction, &sentences);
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
        })
        .filter(|item| !item.original_sentence.is_empty() || !item.changed_sentence.is_empty())
        .collect()
}

/// Mark corrections whose `noul` score is below `threshold` as optional.
pub fn apply_decision_answers(
    corrections: &mut [Correction],
    answers: &HashMap<String, f64>,
    threshold: f64,
) {
    for correction in corrections {
        if answers
            .get(&correction.id)
            .is_some_and(|score| *score < threshold)
        {
            correction.optional = true;
        }
    }
}

/// Ask the configured decision model about every eligible correction and
/// return an updated diff. Failures return an error so the caller can leave
/// the original corrections unchanged.
pub async fn check_optional_corrections(
    provider: &Provider,
    model: &str,
    original: &str,
    diff_result: &DiffResult,
    diagnostics: &[Diagnostic],
    timeout: Duration,
    cancel: &CancellationToken,
) -> Result<DiffResult, String> {
    let items = build_decision_items(original, &diff_result.corrections, diagnostics);
    if items.is_empty() {
        return Ok(diff_result.clone());
    }
    let state = prompts::build_decision_state(&items);
    let questions = prompts::build_decision_questions(&items);
    let raw = client::decision(provider, model, &state, questions, timeout, cancel)
        .await
        .map_err(|error| error.to_string())?;
    let expected: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    let answers = json::parse_decision_answers(&raw, &expected)?;
    let mut updated = diff_result.clone();
    apply_decision_answers(&mut updated.corrections, &answers, DECISION_THRESHOLD);
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::{Category, DiagnosticSource, Severity};
    use crate::llm::mock_server::{MockResponse, MockServer};
    use crate::presets::CorrectionLevel;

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

    fn correction(
        id: &str,
        orig_start: usize,
        orig_end: usize,
        orig: &str,
        replacement: &str,
    ) -> Correction {
        Correction {
            id: id.to_owned(),
            orig_start,
            orig_end,
            orig: orig.to_owned(),
            replacement: replacement.to_owned(),
            category: Category::Style,
            severity: diff::CorrectionSeverity::Low,
            explanation: None,
            suggestions: Vec::new(),
            needs_review: false,
            optional: false,
        }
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
        let items = build_decision_items(original, &result.corrections, &diagnostics);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0].id, "hunk-2");
        assert_eq!(items[0].original_sentence, "It is very good.");
        assert_eq!(items[0].changed_sentence, "It is good.");
    }

    #[test]
    fn harper_spelling_and_grammar_are_never_eligible_but_vale_and_style_are() {
        let original = "teh bad zip wut foo";
        let corrections = vec![
            correction("harper-spelling", 0, 3, "teh", "the"),
            correction("harper-grammar", 4, 7, "bad", "good"),
            correction("harper-style", 8, 11, "zip", "zap"),
            correction("vale-spelling", 12, 15, "wut", "what"),
            correction("vale-grammar", 16, 19, "foo", "bar"),
        ];
        let diagnostics = vec![
            diagnostic(DiagnosticSource::Harper, 0, 3, Category::Spelling),
            diagnostic(DiagnosticSource::Harper, 4, 7, Category::Grammar),
            diagnostic(DiagnosticSource::Harper, 8, 11, Category::Style),
            diagnostic(DiagnosticSource::Vale, 12, 15, Category::Spelling),
            diagnostic(DiagnosticSource::Vale, 16, 19, Category::Grammar),
        ];
        let items = build_decision_items(original, &corrections, &diagnostics);
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        assert!(!ids.contains(&"harper-spelling"));
        assert!(!ids.contains(&"harper-grammar"));
        assert!(ids.contains(&"harper-style"));
        assert!(ids.contains(&"vale-spelling"));
        assert!(ids.contains(&"vale-grammar"));
    }

    #[test]
    fn low_scores_below_threshold_are_marked_optional() {
        let mut corrections = vec![
            correction("low", 0, 1, "a", "b"),
            correction("boundary", 0, 1, "a", "b"),
            correction("high", 0, 1, "a", "b"),
            correction("missing", 0, 1, "a", "b"),
        ];
        let answers = HashMap::from([
            ("low".to_owned(), 0.49),
            ("boundary".to_owned(), 0.5),
            ("high".to_owned(), 0.9),
        ]);
        apply_decision_answers(&mut corrections, &answers, DECISION_THRESHOLD);
        assert!(corrections[0].optional);
        assert!(!corrections[1].optional);
        assert!(!corrections[2].optional);
        assert!(!corrections[3].optional);
    }

    #[test]
    fn check_optional_corrections_posts_only_eligible_changes_and_applies_scores() {
        let original = "This is teh best. It is very good.";
        let corrected = "This is the best. It is good.";
        let diagnostics = vec![diagnostic(
            DiagnosticSource::Harper,
            8,
            11,
            Category::Spelling,
        )];
        let diff_result =
            diff::diff_corrections(original, corrected, &diagnostics, CorrectionLevel::Standard);
        assert_eq!(diff_result.corrections.len(), 2);

        let server = MockServer::start(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v1/systemone");
            let body = request.json();
            assert_eq!(body["model"], "d1");
            let state: serde_json::Value =
                serde_json::from_str(body["state"].as_str().unwrap()).unwrap();
            assert_eq!(state["changes"].as_array().unwrap().len(), 1);
            assert_eq!(state["changes"][0]["id"], "hunk-2");
            assert_eq!(state["changes"][0]["originalSentence"], "It is very good.");
            assert_eq!(state["changes"][0]["changedSentence"], "It is good.");
            let questions = body["questions"].as_object().unwrap();
            assert_eq!(questions.len(), 1);
            assert!(questions.contains_key("hunk-2"));
            assert_eq!(questions["hunk-2"]["type"], "noul");
            assert_eq!(
                questions["hunk-2"]["instructions"],
                prompts::decision_instructions("hunk-2")
            );
            MockResponse::json(
                200,
                r#"{"model":"d1","answers":{"hunk-2":{"type":"noul","noul":0.2}},"usage":{}}"#,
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
            &diagnostics,
            Duration::from_secs(2),
            &CancellationToken::new(),
        ))
        .unwrap();
        assert!(!updated.corrections[0].optional);
        assert!(updated.corrections[1].optional);
        assert_eq!(updated.added_words, diff_result.added_words);
        assert_eq!(updated.removed_words, diff_result.removed_words);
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
                Duration::from_secs(2),
                &CancellationToken::new(),
            ));
            assert!(result.is_err());
        }
    }
}
