//! Self-hosted local/LAN LanguageTool HTTP client (`POST /v2/check`, `en-GB`).
//!
//! Strictly local/offline: public LanguageTool cloud domains are rejected so
//! user text is never sent to a third-party service. LanguageTool diagnostics
//! are used for editor underlines, Stage E substantive verification, and
//! Stage 8 disagreement adjudication — never injected into the rewrite prompt.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::offsets::utf16_to_byte;

use super::{Category, Diagnostic, DiagnosticSource, DiagnosticSuggestion, Severity, dictionary};

pub const DEFAULT_LANGUAGETOOL_URL: &str = "http://localhost:8010";
const LANGUAGETOOL_LANGUAGE: &str = "en-GB";
const MAX_SUGGESTIONS: usize = 5;
/// Small UK English probe that exercises both basic checking (`teh`) and
/// n-gram confusion detection (`put on the breaks` -> `brakes`) in one call.
const PROBE_TEXT: &str = "This is teh test. Don't forget to put on the breaks.";

/// Result of the Settings Test button for a local LanguageTool server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LanguageToolTestResult {
    pub ok: bool,
    pub software: Option<String>,
    pub ngrams_active: Option<bool>,
    pub elapsed_ms: Option<u32>,
    pub explanation: Option<String>,
    pub message: Option<String>,
}

fn extract_host(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if host_port.starts_with('[') {
        host_port.split(']').next().map(|h| h.trim_start_matches('['))
    } else {
        host_port.split(':').next()
    }
}

fn is_public_cloud_host(host: &str) -> bool {
    let lower = host.trim().trim_end_matches('.').to_ascii_lowercase();
    lower == "languagetool.org"
        || lower.ends_with(".languagetool.org")
        || lower == "languagetoolplus.com"
        || lower.ends_with(".languagetoolplus.com")
}

/// Validate and normalise a user-configured LanguageTool server base URL into
/// its `/v2/check` endpoint. Rejects non-HTTP(S) URLs and public LanguageTool
/// cloud hosts.
pub fn check_endpoint(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter a local LanguageTool server URL (e.g. http://localhost:8010).".to_owned());
    }
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("The LanguageTool URL must start with http:// or https://.".to_owned());
    }
    let host = extract_host(trimmed)
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "The LanguageTool URL is missing a host name.".to_owned())?;
    if is_public_cloud_host(host) {
        return Err(
            "Public LanguageTool cloud URLs aren't allowed — point to a local or LAN server (e.g. http://localhost:8010)."
                .to_owned(),
        );
    }
    if trimmed.ends_with("/v2/check") {
        Ok(trimmed.to_owned())
    } else if trimmed.ends_with("/v2") {
        Ok(format!("{trimmed}/check"))
    } else {
        Ok(format!("{trimmed}/v2/check"))
    }
}

fn percent_encode_form_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                out.push('%');
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push(HEX[(other >> 4) as usize] as char);
                out.push(HEX[(other & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn build_check_form_body(text: &str) -> String {
    format!(
        "language={}&level=default&text={}",
        percent_encode_form_component(LANGUAGETOOL_LANGUAGE),
        percent_encode_form_component(text)
    )
}

#[derive(Debug, Deserialize)]
struct LtResponse {
    #[serde(default)]
    software: Option<LtSoftware>,
    #[serde(default)]
    matches: Vec<LtMatch>,
}

#[derive(Debug, Deserialize)]
struct LtSoftware {
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
}

#[derive(Debug, Deserialize)]
struct LtMatch {
    #[serde(default)]
    message: String,
    #[serde(rename = "shortMessage", default)]
    short_message: String,
    offset: usize,
    length: usize,
    #[serde(default)]
    replacements: Vec<LtReplacement>,
    #[serde(default)]
    rule: Option<LtRule>,
}

#[derive(Debug, Deserialize)]
struct LtReplacement {
    #[serde(default)]
    value: String,
}

#[derive(Debug, Deserialize)]
struct LtRule {
    #[serde(default)]
    id: String,
    #[serde(rename = "issueType", default)]
    issue_type: String,
    #[serde(default)]
    category: Option<LtCategory>,
}

#[derive(Debug, Deserialize)]
struct LtCategory {
    #[serde(default)]
    id: String,
}

fn classify_match(rule: Option<&LtRule>) -> (Category, Severity) {
    let Some(rule) = rule else {
        return (Category::Style, Severity::Suggestion);
    };
    let issue = rule.issue_type.trim().to_ascii_lowercase();
    let cat_id = rule
        .category
        .as_ref()
        .map(|c| c.id.trim().to_ascii_uppercase())
        .unwrap_or_default();
    let rule_id = rule.id.trim().to_ascii_uppercase();

    // Check real-word confusion rules BEFORE `issueType == "misspelling"` so
    // n-gram confusion matches (which sometimes carry issueType "misspelling")
    // always classify as Grammar (outranking Harper in Stage 8 adjudication and
    // never suppressed by personal-dictionary spelling filters).
    if cat_id == "CONFUSED_WORDS" || rule_id.contains("CONFUSION") {
        return (Category::Grammar, Severity::Warning);
    }
    if issue == "misspelling" || cat_id == "TYPOS" || rule_id.contains("MORFOLOGIK") {
        return (Category::Spelling, Severity::Warning);
    }
    if cat_id == "CASING" || rule_id.contains("UPPERCASE_SENTENCE_START") {
        return (Category::Capitalisation, Severity::Suggestion);
    }
    if issue == "grammar" || cat_id == "GRAMMAR" {
        return (Category::Grammar, Severity::Warning);
    }
    if issue == "typographical" || cat_id == "PUNCTUATION" || cat_id == "TYPOGRAPHY" {
        return (Category::Punctuation, Severity::Suggestion);
    }
    (Category::Style, Severity::Suggestion)
}

fn is_in_dictionary(span: &str, dictionary_set: &HashSet<String>) -> bool {
    if dictionary_set.is_empty() {
        return false;
    }
    if dictionary_set.contains(&span.trim().to_lowercase()) {
        return true;
    }
    dictionary::normalize_term(span)
        .map(|term| dictionary_set.contains(&term.to_lowercase()))
        .unwrap_or(false)
}

/// Parse a LanguageTool `/v2/check` JSON response into diagnostics with UTF-16
/// offsets, filtering personal-dictionary spelling matches.
pub fn parse_languagetool_output(
    raw: &str,
    source_text: &str,
    dictionary_terms: &[String],
) -> Result<(Vec<Diagnostic>, Option<String>), String> {
    let parsed: LtResponse = serde_json::from_str(raw.trim())
        .map_err(|error| format!("could not parse LanguageTool output: {error}"))?;

    let software = parsed.software.and_then(|sw| {
        let name = sw.name.trim();
        let version = sw.version.trim();
        match (name.is_empty(), version.is_empty()) {
            (false, false) => Some(format!("{name} {version}")),
            (false, true) => Some(name.to_owned()),
            (true, false) => Some(format!("LanguageTool {version}")),
            (true, true) => None,
        }
    });

    let dictionary_set: HashSet<String> = dictionary_terms
        .iter()
        .filter_map(|term| dictionary::normalize_term(term).map(|clean| clean.to_lowercase()))
        .collect();

    let utf16_len = source_text.encode_utf16().count();
    let mut diagnostics = Vec::with_capacity(parsed.matches.len());

    for item in parsed.matches {
        if item.length == 0 || item.offset >= utf16_len {
            continue;
        }
        let start = item.offset;
        let end = (item.offset + item.length).min(utf16_len);
        if start >= end {
            continue;
        }

        let (category, severity) = classify_match(item.rule.as_ref());
        let byte_start = utf16_to_byte(source_text, start);
        let byte_end = utf16_to_byte(source_text, end);
        let matched_span = source_text.get(byte_start..byte_end).unwrap_or_default();

        if category == Category::Spelling && is_in_dictionary(matched_span, &dictionary_set) {
            continue;
        }

        let mut suggestions = Vec::new();
        for replacement in item.replacements {
            if suggestions.len() >= MAX_SUGGESTIONS {
                break;
            }
            if suggestions
                .iter()
                .any(|existing: &DiagnosticSuggestion| existing.replacement == replacement.value)
            {
                continue;
            }
            let label = if replacement.value.is_empty() {
                "Remove".to_owned()
            } else {
                replacement.value.clone()
            };
            suggestions.push(DiagnosticSuggestion {
                label,
                replacement: replacement.value,
            });
        }

        let message = if !item.message.trim().is_empty() {
            item.message.trim().to_owned()
        } else {
            item.short_message.trim().to_owned()
        };
        let rule = item
            .rule
            .map(|r| r.id.trim().to_owned())
            .filter(|id| !id.is_empty());

        diagnostics.push(Diagnostic {
            source: DiagnosticSource::LanguageTool,
            start,
            end,
            category,
            message,
            suggestions,
            severity,
            rule,
        });
    }

    diagnostics.sort_by(|a, b| {
        (a.start, a.end)
            .cmp(&(b.start, b.end))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    Ok((diagnostics, software))
}

async fn send_check_request(
    base_url: &str,
    text: &str,
    timeout: Duration,
) -> Result<String, String> {
    let endpoint = check_endpoint(base_url)?;
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|error| format!("could not prepare HTTP client: {error}"))?;
    let body = build_check_form_body(text);
    let response = client
        .post(&endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .body(body)
        .send()
        .await
        .map_err(|error| {
            if error.is_timeout() {
                format!("LanguageTool timed out at {endpoint}.")
            } else {
                format!("Could not reach LanguageTool at {endpoint} — is it running?")
            }
        })?;

    let status = response.status();
    let raw = response
        .text()
        .await
        .map_err(|error| format!("could not read LanguageTool response: {error}"))?;
    if !status.is_success() {
        let detail = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let detail: String = detail.chars().take(200).collect();
        return Err(if detail.is_empty() {
            format!("LanguageTool returned HTTP {}.", status.as_u16())
        } else {
            format!("LanguageTool returned HTTP {}: {detail}", status.as_u16())
        });
    }
    Ok(raw)
}

/// Run a self-hosted LanguageTool check on `text` (`language=en-GB`).
/// Returns `Err(notice)` when unreachable or misconfigured so callers can show
/// a quiet notice without blocking Harper, Vale, or proofreading.
pub async fn lint(
    base_url: &str,
    text: &str,
    dictionary_terms: &[String],
    timeout: Duration,
) -> Result<Vec<Diagnostic>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let raw = send_check_request(base_url, text, timeout).await?;
    let (diagnostics, _) = parse_languagetool_output(&raw, text, dictionary_terms)?;
    Ok(diagnostics)
}

/// True when the probe diagnostics include a real-word confusion hit for
/// `breaks` -> `brakes`, confirming that LanguageTool's English n-gram model
/// is mounted and active.
fn probe_detected_ngrams(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|d| {
        let is_confusion = d
            .rule
            .as_deref()
            .is_some_and(|id| id.to_ascii_uppercase().contains("CONFUSION"));
        let suggests_brakes = d
            .suggestions
            .iter()
            .any(|s| s.replacement.eq_ignore_ascii_case("brakes"));
        is_confusion || suggests_brakes
    })
}

/// Probe a user-configured LanguageTool server from Settings with one small
/// UK English check and report its software version, n-gram status, and
/// response time.
pub async fn probe_endpoint(base_url: &str, timeout: Duration) -> LanguageToolTestResult {
    let started = Instant::now();
    if let Err(explanation) = check_endpoint(base_url) {
        return LanguageToolTestResult {
            ok: false,
            software: None,
            ngrams_active: None,
            elapsed_ms: None,
            explanation: Some(explanation),
            message: None,
        };
    }

    match send_check_request(base_url, PROBE_TEXT, timeout).await {
        Ok(raw) => match parse_languagetool_output(&raw, PROBE_TEXT, &[]) {
            Ok((diagnostics, software)) => LanguageToolTestResult {
                ok: true,
                software: software.or_else(|| Some("LanguageTool".to_owned())),
                ngrams_active: Some(probe_detected_ngrams(&diagnostics)),
                elapsed_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
                explanation: None,
                message: None,
            },
            Err(error) => LanguageToolTestResult {
                ok: false,
                software: None,
                ngrams_active: None,
                elapsed_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
                explanation: Some("The server answered, but not with LanguageTool /v2/check JSON.".to_owned()),
                message: Some(error),
            },
        },
        Err(error) => LanguageToolTestResult {
            ok: false,
            software: None,
            ngrams_active: None,
            elapsed_ms: Some(started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32),
            explanation: Some(error),
            message: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::mock_server::{MockResponse, MockServer};

    #[test]
    fn check_endpoint_normalises_local_urls_and_blocks_public_cloud() {
        assert_eq!(
            check_endpoint("http://localhost:8010").unwrap(),
            "http://localhost:8010/v2/check"
        );
        assert_eq!(
            check_endpoint("http://127.0.0.1:8010/v2/").unwrap(),
            "http://127.0.0.1:8010/v2/check"
        );
        assert_eq!(
            check_endpoint("http://192.168.1.42:8010/v2/check").unwrap(),
            "http://192.168.1.42:8010/v2/check"
        );

        for blocked in [
            "https://api.languagetool.org",
            "https://api.languagetool.org/v2/check",
            "https://languagetool.org",
            "https://api.languagetoolplus.com/v2/check",
        ] {
            let err = check_endpoint(blocked).unwrap_err();
            assert!(err.contains("cloud"), "expected cloud block for {blocked}: {err}");
        }
        assert!(check_endpoint("ftp://localhost:8010").is_err());
        assert!(check_endpoint("   ").is_err());
    }

    #[test]
    fn form_encoding_encodes_spaces_and_unicode() {
        let body = build_check_form_body("We will meat & greet — café.");
        assert!(body.starts_with("language=en-GB&level=default&text="));
        assert!(body.contains("We+will+meat+%26+greet"));
        assert!(!body.contains(' '));
    }

    #[test]
    fn parses_languagetool_matches_with_utf16_offsets_and_dictionary_filter() {
        let text = "😀 We will meat Obatzda at noon.";
        // 😀 is 2 UTF-16 code units. "meat" = [11, 15], "Obatzda" = [16, 23].
        let raw = r#"{
            "software": {"name": "LanguageTool", "version": "6.5"},
            "matches": [
                {
                    "message": "Did you mean 'meet'?",
                    "shortMessage": "Confused words",
                    "offset": 11,
                    "length": 4,
                    "replacements": [{"value": "meet"}, {"value": "meet"}],
                    "rule": {
                        "id": "CONFUSION_RULE_MEAT_MEET",
                        "issueType": "misspelling",
                        "category": {"id": "CONFUSED_WORDS", "name": "Commonly Confused Words"}
                    }
                },
                {
                    "message": "Possible spelling mistake found.",
                    "offset": 16,
                    "length": 7,
                    "replacements": [{"value": "Obtuse"}],
                    "rule": {
                        "id": "MORFOLOGIK_RULE_EN_GB",
                        "issueType": "misspelling",
                        "category": {"id": "TYPOS", "name": "Possible Typo"}
                    }
                }
            ]
        }"#;

        let (diagnostics, software) =
            parse_languagetool_output(raw, text, &["Obatzda".to_owned()]).unwrap();
        assert_eq!(software.as_deref(), Some("LanguageTool 6.5"));
        assert_eq!(diagnostics.len(), 1);

        let d = &diagnostics[0];
        assert_eq!(d.source, DiagnosticSource::LanguageTool);
        assert_eq!(d.category, Category::Grammar);
        assert_eq!(d.severity, Severity::Warning);
        assert_eq!((d.start, d.end), (11, 15));
        assert_eq!(d.suggestions.len(), 1);
        assert_eq!(d.suggestions[0].replacement, "meet");
        assert_eq!(d.rule.as_deref(), Some("CONFUSION_RULE_MEAT_MEET"));
    }

    #[test]
    fn lint_and_probe_talk_to_local_mock_server() {
        let server = MockServer::start(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/v2/check");
            assert!(request.body.contains("language=en-GB"));
            assert!(request.body.contains("level=default"));
            MockResponse::json(
                200,
                r#"{
                    "software": {"name": "LanguageTool", "version": "6.5"},
                    "matches": [
                        {
                            "message": "Possible spelling mistake found.",
                            "offset": 8,
                            "length": 3,
                            "replacements": [{"value": "the"}],
                            "rule": {
                                "id": "MORFOLOGIK_RULE_EN_GB",
                                "issueType": "misspelling",
                                "category": {"id": "TYPOS"}
                            }
                        },
                        {
                            "message": "Did you mean 'brakes'?",
                            "offset": 45,
                            "length": 6,
                            "replacements": [{"value": "brakes"}],
                            "rule": {
                                "id": "CONFUSION_RULE",
                                "issueType": "misspelling",
                                "category": {"id": "CONFUSED_WORDS"}
                            }
                        }
                    ]
                }"#,
            )
        });

        let probe = tauri::async_runtime::block_on(probe_endpoint(
            &server.url(),
            Duration::from_secs(2),
        ));
        assert!(probe.ok, "{probe:?}");
        assert_eq!(probe.software.as_deref(), Some("LanguageTool 6.5"));
        assert_eq!(probe.ngrams_active, Some(true));

        let diags = tauri::async_runtime::block_on(lint(
            &server.url(),
            "This is teh test.",
            &[],
            Duration::from_secs(2),
        ))
        .unwrap();
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].source, DiagnosticSource::LanguageTool);
        assert_eq!(diags[0].suggestions[0].replacement, "the");
    }
}
