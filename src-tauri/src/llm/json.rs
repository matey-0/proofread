//! Defensive parsing for the JSON-shaped LLM analysis passes.
//!
//! Servers that support `response_format: json_schema` usually return clean
//! JSON, but local servers vary. These parsers ignore thinking blocks, code
//! fences and surrounding prose, extract the first balanced object that
//! actually parses, and validate only the fields the UI needs.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::analysis::repetition::{RepetitionReviewVerdict, RepetitionVerdict};

use super::stream::{strip_fences, strip_think_blocks};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ExplanationReason {
    pub hunk_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ExplanationResult {
    pub summary: String,
    pub reasons: Vec<ExplanationReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ToneAnalysis {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct StyleAnalysis {
    pub tone: ToneAnalysis,
    pub voice_note: String,
}

/// LLM-assessed reading level and complexity score (0-100).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct ReadabilityAssessment {
    /// One of `elementary`, `middle`, `high`, `college` or `graduate`.
    pub level: String,
    pub score: u8,
}

/// Return the exclusive end byte offset of the brace-delimited object that
/// starts at `start`, respecting strings and escapes.
fn matching_brace(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;

    for (offset, ch) in text[start..].char_indices() {
        let index = start + offset;
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + ch.len_utf8());
                }
            }
            _ => {}
        }
    }
    None
}

fn object_candidates(text: &str) -> Vec<&str> {
    let mut candidates = Vec::new();
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'{'
            && let Some(end) = matching_brace(text, index)
        {
            candidates.push(&text[index..end]);
        }
    }
    candidates
}

fn extract_object(raw: &str) -> Result<Map<String, Value>, String> {
    let (without_think, _) = strip_think_blocks(raw);
    let (without_fences, _) = strip_fences(&without_think);
    if without_fences.trim().is_empty() {
        return Err("the model returned no JSON".to_owned());
    }

    let mut last_error: Option<String> = None;
    for candidate in object_candidates(&without_fences) {
        match serde_json::from_str::<Value>(candidate) {
            Ok(Value::Object(object)) => return Ok(object),
            Ok(_) => {}
            Err(error) => last_error = Some(error.to_string()),
        }
    }

    match last_error {
        Some(error) => Err(format!(
            "the model did not return a valid JSON object: {error}"
        )),
        None => Err("the model did not return a JSON object".to_owned()),
    }
}

fn string_field(object: &Map<String, Value>, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(value) = object.get(*name).and_then(Value::as_str) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

pub fn parse_explanation(raw: &str) -> Result<ExplanationResult, String> {
    let object = extract_object(raw)?;
    let summary = string_field(&object, &["summary"])
        .ok_or_else(|| "the explanation JSON is missing a non-empty summary".to_owned())?;

    let mut reasons = Vec::new();
    match object.get("reasons") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            let mut seen = HashSet::new();
            for item in items {
                let Some(item) = item.as_object() else {
                    continue;
                };
                let Some(hunk_id) = string_field(item, &["hunkId", "hunk_id"]) else {
                    continue;
                };
                let Some(reason) = string_field(item, &["reason"]) else {
                    continue;
                };
                if seen.insert(hunk_id.clone()) {
                    reasons.push(ExplanationReason { hunk_id, reason });
                }
            }
        }
        Some(_) => {
            return Err("the explanation JSON field \"reasons\" must be an array".to_owned());
        }
    }

    Ok(ExplanationResult { summary, reasons })
}

fn readability_level(value: &str) -> Option<&'static str> {
    let normalized = value
        .trim()
        .trim_end_matches('.')
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-'], " ");
    let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    match collapsed.as_str() {
        "elementary" | "elementary school" => Some("elementary"),
        "middle" | "middle school" => Some("middle"),
        "high" | "high school" => Some("high"),
        "college" | "college level" => Some("college"),
        "graduate" | "graduate level" | "graduate school" => Some("graduate"),
        _ => None,
    }
}

pub fn parse_readability(raw: &str) -> Result<ReadabilityAssessment, String> {
    let object = extract_object(raw)?;
    let raw_level = string_field(&object, &["level"])
        .ok_or_else(|| "the readability JSON is missing \"level\"".to_owned())?;
    let level = readability_level(&raw_level).ok_or_else(|| {
        "the readability JSON level must be elementary, middle, high, college or graduate"
            .to_owned()
    })?;

    let score = match object.get("score") {
        Some(Value::Number(number)) => number.as_f64(),
        Some(Value::String(text)) => text.trim().parse::<f64>().ok(),
        None | Some(Value::Null) => {
            return Err("the readability JSON is missing \"score\"".to_owned());
        }
        Some(_) => {
            return Err("the readability JSON field \"score\" must be a number".to_owned());
        }
    }
    .ok_or_else(|| "the readability JSON field \"score\" must be a number".to_owned())?;
    if !score.is_finite() || !(0.0..=100.0).contains(&score) {
        return Err("the readability JSON score must be between 0 and 100".to_owned());
    }

    Ok(ReadabilityAssessment {
        level: level.to_owned(),
        score: score.round() as u8,
    })
}

pub fn parse_style(raw: &str) -> Result<StyleAnalysis, String> {
    let object = extract_object(raw)?;
    let tone = object
        .get("tone")
        .and_then(Value::as_object)
        .ok_or_else(|| "the style JSON is missing a \"tone\" object".to_owned())?;
    let label = string_field(tone, &["label"])
        .ok_or_else(|| "the style JSON is missing \"tone.label\"".to_owned())?
        .trim_end_matches('.')
        .to_lowercase();
    if !matches!(label.as_str(), "informal" | "neutral" | "formal") {
        return Err("the style JSON tone.label must be informal, neutral or formal".to_owned());
    }
    let description = string_field(tone, &["description"])
        .ok_or_else(|| "the style JSON is missing \"tone.description\"".to_owned())?;
    let voice_note = match object.get("voiceNote").or_else(|| object.get("voice_note")) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(note)) => note.trim().to_owned(),
        Some(_) => {
            return Err("the style JSON field \"voiceNote\" must be a string".to_owned());
        }
    };

    Ok(StyleAnalysis {
        tone: ToneAnalysis { label, description },
        voice_note,
    })
}

pub fn parse_repetition_review(raw: &str) -> Result<Vec<RepetitionReviewVerdict>, String> {
    let object = extract_object(raw)?;
    let items = match object.get("items") {
        Some(Value::Array(items)) => items,
        None | Some(Value::Null) => {
            return Err("the repetition review JSON is missing \"items\"".to_owned());
        }
        Some(_) => {
            return Err("the repetition review JSON field \"items\" must be an array".to_owned());
        }
    };

    let mut verdicts = Vec::with_capacity(items.len());
    let mut seen = HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let item = item.as_object().ok_or_else(|| {
            format!(
                "the repetition review item {} must be an object",
                index + 1
            )
        })?;
        let id = string_field(item, &["id"]).ok_or_else(|| {
            format!(
                "the repetition review item {} is missing a non-empty \"id\"",
                index + 1
            )
        })?;
        let raw_verdict = string_field(item, &["verdict"])
            .ok_or_else(|| format!("the repetition review item “{id}” is missing \"verdict\""))?;
        let verdict = match raw_verdict
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "intentional" => RepetitionVerdict::Intentional,
            "distracting" => RepetitionVerdict::Distracting,
            _ => {
                return Err(format!(
                    "the repetition review item “{id}” verdict must be intentional or distracting"
                ));
            }
        };
        let reason = string_field(item, &["reason"])
            .ok_or_else(|| format!("the repetition review item “{id}” is missing a non-empty \"reason\""))?;
        if !seen.insert(id.clone()) {
            return Err(format!(
                "the repetition review contains duplicate id “{id}”"
            ));
        }
        verdicts.push(RepetitionReviewVerdict {
            id,
            verdict,
            reason,
        });
    }
    Ok(verdicts)
}

/// Extract an error message from a System One error payload. The shared
/// decision API uses `error` and `message`; servers may also wrap the error
/// text in an `error` object.
fn decision_error_detail(object: &Map<String, Value>) -> Option<String> {
    let error = object.get("error").filter(|value| !value.is_null())?;
    let code = error
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .or_else(|| {
            error
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        });
    let message = object
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    Some(match (code, message) {
        (Some(code), Some(message)) => format!("{code}: {message}"),
        (Some(code), None) => code.to_owned(),
        (None, Some(message)) => message.to_owned(),
        (None, None) => "unknown decision server error".to_owned(),
    })
}

/// Parse `answers.<id>.noul` probabilities from a System One decision
/// response. Every requested id must have a finite probability in `0..=1`.
/// Only the fields defined by the shared API are inspected; extra fields such
/// as `usage`, `confidence`, `probabilities`, `legend`, extra answers or
/// provider-specific metadata are ignored.
pub fn parse_decision_answers(
    raw: &str,
    expected_ids: &[&str],
) -> Result<HashMap<String, f64>, String> {
    let value: Value = serde_json::from_str(raw.trim())
        .map_err(|error| format!("the decision response was not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the decision response must be a JSON object".to_owned())?;

    if let Some(detail) = decision_error_detail(object) {
        return Err(format!("the decision server reported an error: {detail}"));
    }

    if expected_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let answers = object
        .get("answers")
        .and_then(Value::as_object)
        .ok_or_else(|| "the decision response is missing an \"answers\" object".to_owned())?;

    let mut result = HashMap::with_capacity(expected_ids.len());
    for id in expected_ids {
        let answer = answers
            .get(*id)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("the decision response is missing an answer for “{id}”"))?;
        if let Some(detail) = decision_error_detail(answer) {
            return Err(format!("the decision server reported an error: {detail}"));
        }
        let raw_noul = answer
            .get("noul")
            .ok_or_else(|| format!("the decision answer for “{id}” is missing \"noul\""))?;
        let noul = match raw_noul {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().parse::<f64>().ok(),
            _ => None,
        }
        .ok_or_else(|| format!("the decision answer for “{id}” has a non-numeric \"noul\""))?;
        if !noul.is_finite() || !(0.0..=1.0).contains(&noul) {
            return Err(format!(
                "the decision answer for “{id}” must have \"noul\" between 0 and 1"
            ));
        }
        result.insert((*id).to_owned(), noul);
    }
    Ok(result)
}

/// Parsed result of one System One `choice` question.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceAnswer {
    pub choice: String,
    pub probabilities: HashMap<String, f64>,
    pub confidence: Option<f64>,
}

impl ChoiceAnswer {
    /// Probability assigned to `key`, falling back to `1.0` when `probabilities`
    /// was omitted by the server and `choice == key` (or `0.0` otherwise).
    pub fn probability_of(&self, key: &str) -> f64 {
        if let Some(prob) = self.probabilities.get(key) {
            return *prob;
        }
        if self.choice == key { 1.0 } else { 0.0 }
    }
}

/// Parse `answers.<id>.choice` (and optional `probabilities`/`confidence`)
/// from a System One `choice` response.
pub fn parse_decision_choices(
    raw: &str,
    expected_ids: &[&str],
    allowed_choices: &[&str],
) -> Result<HashMap<String, ChoiceAnswer>, String> {
    let value: Value = serde_json::from_str(raw.trim())
        .map_err(|error| format!("the decision response was not valid JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the decision response must be a JSON object".to_owned())?;

    if let Some(detail) = decision_error_detail(object) {
        return Err(format!("the decision server reported an error: {detail}"));
    }

    if expected_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let answers = object
        .get("answers")
        .and_then(Value::as_object)
        .ok_or_else(|| "the decision response is missing an \"answers\" object".to_owned())?;

    let mut result = HashMap::with_capacity(expected_ids.len());
    for id in expected_ids {
        let answer = answers
            .get(*id)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("the decision response is missing an answer for “{id}”"))?;
        if let Some(detail) = decision_error_detail(answer) {
            return Err(format!("the decision server reported an error: {detail}"));
        }
        let choice = answer
            .get("choice")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("the decision answer for “{id}” is missing \"choice\""))?
            .to_owned();
        if !allowed_choices.is_empty() && !allowed_choices.contains(&choice.as_str()) {
            return Err(format!(
                "the decision answer for “{id}” returned unexpected choice “{choice}”"
            ));
        }

        let mut probabilities = HashMap::new();
        if let Some(probs) = answer.get("probabilities").and_then(Value::as_object) {
            for (key, raw_prob) in probs {
                let prob = match raw_prob {
                    Value::Number(number) => number.as_f64(),
                    Value::String(text) => text.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .ok_or_else(|| {
                    format!(
                        "the decision answer for “{id}” has a non-numeric probability for “{key}”"
                    )
                })?;
                if !prob.is_finite() || !(0.0..=1.0).contains(&prob) {
                    return Err(format!(
                        "the decision answer for “{id}” probability for “{key}” must be between 0 and 1"
                    ));
                }
                probabilities.insert(key.clone(), prob);
            }
        }

        let confidence = answer.get("confidence").and_then(|raw_conf| match raw_conf {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().parse::<f64>().ok(),
            _ => None,
        });

        result.insert(
            (*id).to_owned(),
            ChoiceAnswer {
                choice,
                probabilities,
                confidence,
            },
        );
    }
    Ok(result)
}

/// Parse the lightweight main-model JSON critic fallback response.
///
/// Maps each expected sentence group id to `true` only when the critic reports
/// `changesMeaning: true` with `confidence: "high"` (flagging confident yeses
/// only). Every expected id must be present once.
pub fn parse_meaning_critic(
    raw: &str,
    expected_ids: &[&str],
) -> Result<HashMap<String, bool>, String> {
    let object = extract_object(raw)?;
    let items = match object.get("items") {
        Some(Value::Array(items)) => items,
        None | Some(Value::Null) => {
            return Err("the meaning check JSON is missing \"items\"".to_owned());
        }
        Some(_) => {
            return Err("the meaning check JSON field \"items\" must be an array".to_owned());
        }
    };

    if expected_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut result = HashMap::with_capacity(expected_ids.len());
    for (index, item) in items.iter().enumerate() {
        let item = item.as_object().ok_or_else(|| {
            format!("the meaning check item {} must be an object", index + 1)
        })?;
        let id = string_field(item, &["id"]).ok_or_else(|| {
            format!("the meaning check item {} is missing \"id\"", index + 1)
        })?;
        let changes_meaning = item
            .get("changesMeaning")
            .or_else(|| item.get("changes_meaning"))
            .and_then(Value::as_bool)
            .ok_or_else(|| {
                format!("the meaning check item “{id}” must have boolean \"changesMeaning\"")
            })?;
        let confidence = string_field(item, &["confidence"])
            .ok_or_else(|| {
                format!("the meaning check item “{id}” is missing \"confidence\"")
            })?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if !matches!(confidence.as_str(), "low" | "medium" | "high") {
            return Err(format!(
                "the meaning check item “{id}” confidence must be low, medium or high"
            ));
        }
        if result
            .insert(id.clone(), changes_meaning && confidence == "high")
            .is_some()
        {
            return Err(format!("the meaning check contains duplicate id “{id}”"));
        }
    }

    let mut filtered = HashMap::with_capacity(expected_ids.len());
    for id in expected_ids {
        let flagged = result
            .get(*id)
            .copied()
            .ok_or_else(|| format!("the meaning check is missing an answer for “{id}”"))?;
        filtered.insert((*id).to_owned(), flagged);
    }
    Ok(filtered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explanation_json(summary: &str, hunk_id: &str) -> String {
        format!(
            r#"{{"summary":"{summary}","reasons":[{{"hunkId":"{hunk_id}","reason":"Clearer phrasing."}},{{"hunkId":"","reason":"ignored"}},{{"hunkId":"h2","reason":"   "}}]}}"#
        )
    }

    #[test]
    fn extracts_json_from_fences_preamble_and_trailing_prose() {
        let raw = format!(
            "Here is the result:\n```json\n{}\n```\nHope that helps.",
            explanation_json("Changes clarify the sentence.", "h1")
        );
        let parsed = parse_explanation(&raw).unwrap();
        assert_eq!(parsed.summary, "Changes clarify the sentence.");
        assert_eq!(
            parsed.reasons,
            vec![ExplanationReason {
                hunk_id: "h1".to_owned(),
                reason: "Clearer phrasing.".to_owned(),
            }]
        );
    }

    #[test]
    fn braces_inside_strings_do_not_break_balance_scanning() {
        let raw = r#"prefix {"summary":"Use {braces} here","reasons":[{"hunkId":"a}b","reason":"ok"}]} suffix {"summary":"later"}"#;
        let parsed = parse_explanation(raw).unwrap();
        assert_eq!(parsed.summary, "Use {braces} here");
        assert_eq!(parsed.reasons[0].hunk_id, "a}b");
    }

    #[test]
    fn invalid_first_braces_fall_through_to_valid_object() {
        let raw = r#"prose {not json} then {"summary":"Good.","reasons":[]}"#;
        assert_eq!(parse_explanation(raw).unwrap().summary, "Good.");
    }

    #[test]
    fn thinking_blocks_and_markdown_fences_are_ignored() {
        let open = ["<", "think>"].concat();
        let close = ["</", "think>"].concat();
        let raw = format!(
            "{open}hidden{{\"summary\":\"bad\"}}{close}\n```\n{}\n```",
            explanation_json("Visible summary.", "h")
        );
        let parsed = parse_explanation(&raw).unwrap();
        assert_eq!(parsed.summary, "Visible summary.");
    }

    #[test]
    fn explanation_accepts_snake_case_hunk_ids_and_tolerates_missing_reasons() {
        let raw =
            r#"{"summary":"One change.","reasons":[{"hunk_id":"c1","reason":"Fixes grammar."}]}"#;
        let parsed = parse_explanation(raw).unwrap();
        assert_eq!(parsed.reasons[0].hunk_id, "c1");

        let no_reasons = parse_explanation(r#"{"summary":"Done."}"#).unwrap();
        assert!(no_reasons.reasons.is_empty());
    }

    #[test]
    fn malformed_or_incomplete_explanations_are_errors() {
        assert!(parse_explanation("").is_err());
        assert!(parse_explanation("not json").is_err());
        assert!(parse_explanation(r#"{"reasons":[]}"#).is_err());
        assert!(parse_explanation(r#"{"summary":"   ","reasons":[]}"#).is_err());
        assert!(parse_explanation(r#"{"summary":"x","reasons":{}}"#).is_err());
        assert!(parse_explanation(r#"{"summary":"x""#).is_err());
    }

    #[test]
    fn parses_style_tone_and_voice_note() {
        let raw = r#"{"tone":{"label":"Formal","description":"Measured and precise."},"voiceNote":"Mostly active."}"#;
        let parsed = parse_style(raw).unwrap();
        assert_eq!(
            parsed,
            StyleAnalysis {
                tone: ToneAnalysis {
                    label: "formal".to_owned(),
                    description: "Measured and precise.".to_owned(),
                },
                voice_note: "Mostly active.".to_owned(),
            }
        );
    }

    #[test]
    fn parses_readability_level_and_score() {
        assert_eq!(
            parse_readability(r#"{"level":"college","score":72}"#).unwrap(),
            ReadabilityAssessment {
                level: "college".to_owned(),
                score: 72,
            }
        );
        assert_eq!(
            parse_readability(r#"{"level":"High School.","score":"55"}"#)
                .unwrap()
                .level,
            "high"
        );
        assert_eq!(
            parse_readability(r#"{"level":"middle_school","score":35.4}"#)
                .unwrap()
                .score,
            35
        );
    }

    #[test]
    fn readability_rejects_missing_out_of_range_or_unknown_fields() {
        assert!(parse_readability("").is_err());
        assert!(parse_readability("not json").is_err());
        assert!(parse_readability(r#"{"level":"elementary"}"#).is_err());
        assert!(parse_readability(r#"{"score":20}"#).is_err());
        assert!(parse_readability(r#"{"level":"high","score":101}"#).is_err());
        assert!(parse_readability(r#"{"level":"high","score":-1}"#).is_err());
        assert!(parse_readability(r#"{"level":"high","score":"lots"}"#).is_err());
        assert!(parse_readability(r#"{"level":"primary","score":20}"#).is_err());
    }

    #[test]
    fn parses_repetition_review_verdicts_and_reasons() {
        let raw = r#"{"items":[{"id":"word:echo","verdict":"Intentional","reason":"Builds rhythm."},{"id":"phrase:quiet river","verdict":"distracting.","reason":"Could be varied."}]}"#;
        let parsed = parse_repetition_review(raw).unwrap();
        assert_eq!(
            parsed,
            vec![
                RepetitionReviewVerdict {
                    id: "word:echo".to_owned(),
                    verdict: RepetitionVerdict::Intentional,
                    reason: "Builds rhythm.".to_owned(),
                },
                RepetitionReviewVerdict {
                    id: "phrase:quiet river".to_owned(),
                    verdict: RepetitionVerdict::Distracting,
                    reason: "Could be varied.".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn repetition_review_is_extracted_from_fences_and_preamble() {
        let raw = "Here you go:\n```json\n{\"items\":[{\"id\":\"word:cat\",\"verdict\":\"distracting\",\"reason\":\"Unvaried.\"}]}\n```\nDone.";
        let parsed = parse_repetition_review(raw).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "word:cat");
    }

    #[test]
    fn malformed_or_incomplete_repetition_reviews_are_errors() {
        assert!(parse_repetition_review("").is_err());
        assert!(parse_repetition_review("not json").is_err());
        assert!(parse_repetition_review(r#"{}"#).is_err());
        assert!(parse_repetition_review(r#"{"items":{}}"#).is_err());
        assert!(parse_repetition_review(r#"{"items":[{"id":"word:x"}]}"#).is_err());
        assert!(
            parse_repetition_review(
                r#"{"items":[{"id":"word:x","verdict":"maybe","reason":"No."}]}"#
            )
            .is_err()
        );
        assert!(
            parse_repetition_review(
                r#"{"items":[{"id":"word:x","verdict":"intentional","reason":"  "}]}"#
            )
            .is_err()
        );
        assert!(
            parse_repetition_review(
                r#"{"items":[{"id":"","verdict":"intentional","reason":"Ok."}]}"#
            )
            .is_err()
        );
        assert!(
            parse_repetition_review(
                r#"{"items":[
                    {"id":"word:x","verdict":"intentional","reason":"Ok."},
                    {"id":"word:x","verdict":"distracting","reason":"No."}
                ]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn parses_decision_answers_for_every_requested_id() {
        let raw = r#"{"model":"d1","answers":{"c1":{"type":"noul","noul":0.25},"c2":{"type":"noul","noul":"0.75"}},"usage":{}}"#;
        let parsed = parse_decision_answers(raw, &["c1", "c2"]).unwrap();
        assert_eq!(parsed.get("c1"), Some(&0.25));
        assert_eq!(parsed.get("c2"), Some(&0.75));
        assert!(parse_decision_answers(raw, &[]).unwrap().is_empty());
    }

    #[test]
    fn decision_answers_ignore_extra_fields_and_unrequested_answers() {
        // Ollama includes usage and `type`; FastFlowLM may omit `model`,
        // include confidence/probabilities/legend and answer other questions.
        let ollama = r#"{
            "model":"nimble",
            "answers":{
                "c1":{"type":"noul","noul":0.25,"confidence":0.9},
                "c2":{"type":"noul","noul":"0.75","confidence":0.1},
                "other":{"type":"choice","choice":"bug","probabilities":{"bug":0.9}}
            },
            "usage":{"input_tokens":174,"output_tokens":1},
            "server_extension":{"trace":"ignored"}
        }"#;
        let parsed = parse_decision_answers(ollama, &["c1", "c2"]).unwrap();
        assert_eq!(parsed.get("c1"), Some(&0.25));
        assert_eq!(parsed.get("c2"), Some(&0.75));

        let flm = r#"{
            "answers":{"c1":{"noul":0.4},"c2":{"type":"noul","noul":0.6,"extra":[1,2,3]}},
            "usage":{"input_tokens":190,"output_tokens":0}
        }"#;
        let parsed = parse_decision_answers(flm, &["c1", "c2"]).unwrap();
        assert_eq!(parsed.get("c1"), Some(&0.4));
        assert_eq!(parsed.get("c2"), Some(&0.6));
    }

    #[test]
    fn decision_answers_report_per_answer_and_wrapped_errors() {
        let per_answer = r#"{"answers":{"c1":{"type":"error","error":"max_length_exceeded","message":"Too long."}}}"#;
        let error = parse_decision_answers(per_answer, &["c1"]).unwrap_err();
        assert!(error.contains("max_length_exceeded"), "{error}");
        assert!(error.contains("Too long."), "{error}");

        let wrapped = r#"{"error":{"message":"model 'llama3' is not a decision model"}}"#;
        let error = parse_decision_answers(wrapped, &["c1"]).unwrap_err();
        assert!(error.contains("not a decision model"), "{error}");
    }

    #[test]
    fn decision_answers_reject_error_payloads_and_malformed_values() {
        let error_payload =
            r#"{"type":"error","error":"max_length_exceeded","message":"Too many questions."}"#;
        let error = parse_decision_answers(error_payload, &["c1"]).unwrap_err();
        assert!(error.contains("max_length_exceeded"), "{error}");

        for raw in [
            "",
            "not json",
            "[]",
            r#"{}"#,
            r#"{"answers":[]}"#,
            r#"{"answers":{"c1":{"type":"noul"}}}"#,
            r#"{"answers":{"c1":{"noul":"high"}}}"#,
            r#"{"answers":{"c1":{"noul":1.2}}}"#,
            r#"{"answers":{"c1":{"noul":-0.1}}}"#,
        ] {
            assert!(
                parse_decision_answers(raw, &["c1"]).is_err(),
                "expected error for {raw}"
            );
        }
        assert!(
            parse_decision_answers(r#"{"answers":{"c1":{"noul":0.2}}}"#, &["c1", "c2"]).is_err()
        );
    }

    #[test]
    fn style_tolerates_missing_voice_note_and_rejects_missing_tone() {
        let parsed =
            parse_style(r#"{"tone":{"label":"neutral","description":"Plain prose."}}"#).unwrap();
        assert_eq!(parsed.voice_note, "");
        assert!(parse_style(r#"{"voiceNote":"Hi."}"#).is_err());
        assert!(parse_style(r#"{"tone":{"label":""},"voiceNote":""}"#).is_err());
        assert!(parse_style(r#"{"tone":{"label":"x","description":"y"},"voiceNote":3}"#).is_err());
        assert!(parse_style(r#"{"tone":{"label":"persuasive","description":"Direct."}}"#).is_err());
        assert_eq!(
            parse_style(r#"{"tone":{"label":"Formal.","description":"Direct."}}"#)
                .unwrap()
                .tone
                .label,
            "formal"
        );
    }

    #[test]
    fn parses_meaning_critic_and_flags_only_confident_yeses() {
        let raw = r#"```json
        {"items":[
            {"id":"sent-1","changesMeaning":true,"confidence":"high"},
            {"id":"sent-2","changesMeaning":true,"confidence":"medium"},
            {"id":"sent-3","changesMeaning":false,"confidence":"high"}
        ]}
        ```"#;
        let parsed = parse_meaning_critic(raw, &["sent-1", "sent-2", "sent-3"]).unwrap();
        assert_eq!(parsed.get("sent-1"), Some(&true));
        assert_eq!(parsed.get("sent-2"), Some(&false));
        assert_eq!(parsed.get("sent-3"), Some(&false));

        assert!(parse_meaning_critic(r#"{"items":[]}"#, &["sent-1"]).is_err());
        assert!(
            parse_meaning_critic(
                r#"{"items":[{"id":"sent-1","changesMeaning":true,"confidence":"sure"}]}"#,
                &["sent-1"]
            )
            .is_err()
        );
    }

    #[test]
    fn parses_decision_choice_answers_and_validates_bounds() {
        let raw = r#"{
            "model":"d3-mini",
            "answers":{
                "disagree-1":{
                    "type":"choice",
                    "choice":"linter",
                    "probabilities":{"original":0.12,"model":0.24,"linter":0.64},
                    "confidence":0.42
                }
            },
            "usage":{"input_tokens":180,"output_tokens":0}
        }"#;
        let parsed =
            parse_decision_choices(raw, &["disagree-1"], &["original", "model", "linter"])
                .unwrap();
        let ans = parsed.get("disagree-1").unwrap();
        assert_eq!(ans.choice, "linter");
        assert!((ans.probability_of("linter") - 0.64).abs() < 1e-6);
        assert!((ans.probability_of("original") - 0.12).abs() < 1e-6);
        assert!((ans.confidence.unwrap() - 0.42).abs() < 1e-6);

        // Servers omitting probabilities fall back cleanly to 1.0 for the winner.
        let minimal = r#"{"answers":{"d1":{"type":"choice","choice":"original"}}}"#;
        let parsed_min =
            parse_decision_choices(minimal, &["d1"], &["original", "linter"]).unwrap();
        assert_eq!(parsed_min["d1"].probability_of("original"), 1.0);
        assert_eq!(parsed_min["d1"].probability_of("linter"), 0.0);

        // Rejects unexpected choice values and out-of-range probabilities.
        assert!(
            parse_decision_choices(
                r#"{"answers":{"d1":{"type":"choice","choice":"unknown"}}}"#,
                &["d1"],
                &["original", "linter"],
            )
            .is_err()
        );
        assert!(
            parse_decision_choices(
                r#"{"answers":{"d1":{"type":"choice","choice":"linter","probabilities":{"linter":1.5}}}}"#,
                &["d1"],
                &["original", "linter"],
            )
            .is_err()
        );
    }
}
