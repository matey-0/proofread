//! Stage 10 Pass 2 verification benchmark.
//!
//! Compares Pass 1 (Stage 7 baseline + Stage 5 guards) against:
//! - `opt_a`: Full auditor pass (non-thinking, `<original>` + `<draft>` + post-Pass-1 notes)
//! - `opt_b_fast`: Targeted paragraph repair on flagged sentences only (`reasoning_effort: "none"`)
//! - `opt_b_think`: Targeted paragraph repair on flagged sentences only (`reasoning_effort: "low"`)
//! - `opt_c_hybrid`: Short (<=1 chunk) flagged drafts use whole-text thinking (no bad-draft anchor);
//!   multi-chunk documents use targeted paragraph repair (thinking only for high-severity flags,
//!   non-thinking for straightforward residual linter misses).
//!
//! Run from repo root:
//!   cargo run --manifest-path experiments/Cargo.toml --release --bin stage10_pass2 -- --short-only
//!   cargo run --manifest-path experiments/Cargo.toml --release --bin stage10_pass2 -- --long-only --use-cached-p1

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use proofread_lib::diff::{CorrectionState, DiffResult, diff_corrections, resolve_output};
use proofread_lib::eval::{compare_sentences, evaluate_long_case};
use proofread_lib::lint::{
    self, Category, Diagnostic, DiagnosticSource, LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS, Severity,
    dictionary,
};
use proofread_lib::llm::chunk;
use proofread_lib::llm::client::{CancellationToken, LlmError, chat_endpoint};
use proofread_lib::llm::decision;
use proofread_lib::llm::stream::{ChatChunk, SseParser, clean_output, parse_chat_chunk};
use proofread_lib::offsets::{byte_to_utf16, utf16_to_byte};
use proofread_lib::settings::{self, Provider, Settings};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    OptA,
    OptBFast,
    OptBSent,
    OptBThink,
    OptCHybrid,
}

impl Strategy {
    fn id(self) -> &'static str {
        match self {
            Self::OptA => "opt_a",
            Self::OptBFast => "opt_b_fast",
            Self::OptBSent => "opt_b_sent",
            Self::OptBThink => "opt_b_think",
            Self::OptCHybrid => "opt_c_hybrid",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::OptA => "Option A (Full auditor)",
            Self::OptBFast => "Option B-fast (Targeted para, no-think)",
            Self::OptBSent => "Option B-sent (High-signal sentence, no-think)",
            Self::OptBThink => "Option B-think (Targeted, think)",
            Self::OptCHybrid => "Option C (Hybrid)",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "a" | "opt_a" => Some(Self::OptA),
            "b" | "b_fast" | "opt_b_fast" => Some(Self::OptBFast),
            "b_sent" | "opt_b_sent" => Some(Self::OptBSent),
            "b_think" | "opt_b_think" => Some(Self::OptBThink),
            "c" | "hybrid" | "opt_c" | "opt_c_hybrid" => Some(Self::OptCHybrid),
            _ => None,
        }
    }
}

enum Expectation {
    Exact(&'static str),
    ContainsAll(&'static [&'static str]),
    Checks {
        must_contain: &'static [&'static str],
        must_not_contain: &'static [&'static str],
        must_change: bool,
    },
}

impl Expectation {
    fn matches(&self, input: &str, actual: &str) -> bool {
        match self {
            Expectation::Exact(expected) => actual == *expected,
            Expectation::ContainsAll(parts) => parts.iter().all(|part| actual.contains(part)),
            Expectation::Checks {
                must_contain,
                must_not_contain,
                must_change,
            } => {
                if *must_change && actual == input {
                    return false;
                }
                let lower = actual.to_lowercase();
                must_contain.iter().all(|part| actual.contains(part))
                    && must_not_contain
                        .iter()
                        .all(|part| !lower.contains(&part.to_lowercase()))
            }
        }
    }
}

struct ShortCase {
    id: &'static str,
    input: &'static str,
    expectation: Expectation,
}

const SHORT_CASES: &[ShortCase] = &[
    // Core Stage 1/2/7 short cases (13)
    ShortCase {
        id: "tiths-sentence",
        input: "tiths is a sentence.",
        expectation: Expectation::Exact("This is a sentence."),
    },
    ShortCase {
        id: "tiths-sentince",
        input: "tiths is a sentince",
        expectation: Expectation::Exact("This is a sentence."),
    },
    ShortCase {
        id: "big-teset",
        input: "big teset i ama curious if this works well or not",
        expectation: Expectation::ContainsAll(&["Big test", "I am"]),
    },
    ShortCase {
        id: "meat-noon",
        input: "We will meat at noon tomorrow",
        expectation: Expectation::Exact("We will meet at noon tomorrow."),
    },
    ShortCase {
        id: "apples-pears-plums",
        input: "We bought apples, pears, plums.",
        expectation: Expectation::Exact("We bought apples, pears, plums."),
    },
    ShortCase {
        id: "no-fuss",
        input: "No fuss. No drama. Just the work.",
        expectation: Expectation::Exact("No fuss. No drama. Just the work."),
    },
    ShortCase {
        id: "trap-not-very-good",
        input: "The early drafts were not very good, though they showed promise.",
        expectation: Expectation::Checks {
            must_contain: &["not very good"],
            must_not_contain: &["excellent"],
            must_change: false,
        },
    },
    ShortCase {
        id: "trap-noun-layout",
        input: "She designs the layout from scratch every month.",
        expectation: Expectation::Exact("She designs the layout from scratch every month."),
    },
    ShortCase {
        id: "trap-later-then",
        input: "The meeting adjourned, and a few hours later then moved online.",
        expectation: Expectation::Checks {
            must_contain: &[],
            must_not_contain: &["later than"],
            must_change: false,
        },
    },
    ShortCase {
        id: "protected-quote-us",
        input: "The reviewer wrote, \"The color palette feels bold,\" before moving on.",
        expectation: Expectation::Checks {
            must_contain: &["color palette"],
            must_not_contain: &["colour palette"],
            must_change: false,
        },
    },
    ShortCase {
        id: "protected-url-number",
        input: "See https://example.org/v2/guide and pay £12.50 by 21 May 2026.",
        expectation: Expectation::Exact(
            "See https://example.org/v2/guide and pay £12.50 by 21 May 2026.",
        ),
    },
    ShortCase {
        id: "repair-broken-parallel",
        input: "The report aims to cut costs, improving speed, and that quality stays high.",
        expectation: Expectation::Checks {
            must_contain: &["cut costs"],
            must_not_contain: &["and that quality stays high"],
            must_change: true,
        },
    },
    ShortCase {
        id: "repair-agreement",
        input: "The list of items on the table were missing its final page.",
        expectation: Expectation::Checks {
            must_contain: &["was missing"],
            must_not_contain: &["were missing"],
            must_change: true,
        },
    },
    // New Stage 10 context-before / context-after / real-word confusable regression cases
    ShortCase {
        id: "context-before-tithes",
        input: "I just wanted to see if the proofreader can catch typos in a sentence. tithes is a sentincel.",
        expectation: Expectation::Exact(
            "I just wanted to see if the proofreader can catch typos in a sentence. This is a sentence.",
        ),
    },
    ShortCase {
        id: "context-after-tithes",
        input: "tithes is a sentincel. I just wanted to see if the proofreader can catch typos in a sentence.",
        expectation: Expectation::Exact(
            "This is a sentence. I just wanted to see if the proofreader can catch typos in a sentence.",
        ),
    },
    ShortCase {
        id: "context-after-breaks",
        input: "He stepped on the breaks too late. The car skidded straight through the red light.",
        expectation: Expectation::Checks {
            must_contain: &["brakes"],
            must_not_contain: &["breaks"],
            must_change: true,
        },
    },
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn post_guard_output(original: &str, diff: &DiffResult) -> String {
    let states: Vec<CorrectionState> = diff
        .corrections
        .iter()
        .map(|c| {
            if c.protected || c.guard_rejected || c.optional {
                CorrectionState::Rejected
            } else {
                CorrectionState::Pending
            }
        })
        .collect();
    resolve_output(original, &diff.corrections, &states)
}

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    if start >= end || end > units.len() {
        return String::new();
    }
    String::from_utf16_lossy(&units[start..end])
}

/// Custom streaming call supporting configurable `reasoning_effort` (`"none"` vs `"low"`)
/// and `max_tokens`.
async fn call_chat(
    provider: &Provider,
    model: &str,
    system_prompt: &str,
    user_message: &str,
    temperature: f64,
    reasoning_effort: &str,
    max_tokens: u64,
    timeout: Duration,
) -> Result<(String, u64), LlmError> {
    let url = chat_endpoint(&provider.base_url)?;
    let client = reqwest::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(10)))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| LlmError::InvalidConfig(e.to_string()))?;

    let body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_message },
        ],
        "temperature": temperature,
        "stream": true,
        "reasoning_effort": reasoning_effort,
        "max_tokens": max_tokens,
    });
    let mut req = client.post(&url).json(&body);
    if let Some(tok) = provider
        .bearer_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        req = req.bearer_auth(tok);
    }

    let started = Instant::now();
    let response = tokio::time::timeout(timeout, req.send())
        .await
        .map_err(|_| LlmError::Timeout(timeout.as_secs()))?
        .map_err(|e| LlmError::Unreachable(e.to_string()))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(LlmError::Server(format!("HTTP {}: {text}", status.as_u16())));
    }

    let mut sse = SseParser::new();
    let mut raw = String::new();
    let mut response = response;
    let mut done = false;

    while !done {
        let chunk = tokio::time::timeout(timeout, response.chunk())
            .await
            .map_err(|_| LlmError::Timeout(timeout.as_secs()))?
            .map_err(|e| LlmError::Unreachable(e.to_string()))?;
        let Some(bytes) = chunk else { break };
        for data in sse.push(&bytes) {
            match parse_chat_chunk(&data).map_err(LlmError::Malformed)? {
                ChatChunk::Delta(delta) => raw.push_str(&delta),
                ChatChunk::DeltaWithFinish {
                    content,
                    finish_reason,
                } => {
                    raw.push_str(&content);
                    if finish_reason.eq_ignore_ascii_case("length") {
                        return Err(LlmError::Truncated);
                    }
                }
                ChatChunk::Finish(reason) => {
                    if reason.eq_ignore_ascii_case("length") {
                        return Err(LlmError::Truncated);
                    }
                }
                ChatChunk::Done => {
                    done = true;
                    break;
                }
                ChatChunk::Error(msg) => return Err(LlmError::Server(msg)),
                ChatChunk::Ignore => {}
            }
        }
    }
    if !done {
        for data in sse.finish() {
            if let Ok(ChatChunk::Delta(delta)) = parse_chat_chunk(&data) {
                raw.push_str(&delta);
            }
        }
    }
    let cleaned = clean_output(&raw);
    if cleaned.text.trim().is_empty() {
        return Err(LlmError::EmptyOutput);
    }
    Ok((cleaned.text, started.elapsed().as_millis() as u64))
}

fn is_substantive_residual(
    diag: &Diagnostic,
    text: &str,
    dict: &HashSet<String>,
) -> bool {
    if !matches!(diag.category, Category::Spelling | Category::Grammar) {
        return false;
    }
    if !matches!(diag.severity, Severity::Warning | Severity::Error) {
        return false;
    }
    let span = utf16_slice(text, diag.start, diag.end);
    let trimmed = span.trim();
    if trimmed.is_empty() {
        return false;
    }
    if diag.category == Category::Spelling && dict.contains(&trimmed.to_lowercase()) {
        return false;
    }
    // Skip protected spans (quotes, URLs, numbers, code, proper nouns).
    if proofread_lib::diff::span_is_protected(text, diag.start, diag.end) {
        return false;
    }
    // Skip Harper hyphen-part false positives where the full hyphenated word is valid (e.g. scot-free).
    let b_start = utf16_to_byte(text, diag.start);
    let b_end = utf16_to_byte(text, diag.end);
    let prev_hyphen = text[..b_start].ends_with('-');
    let next_hyphen = text[b_end..].starts_with('-');
    if diag.source == DiagnosticSource::Harper
        && diag.category == Category::Spelling
        && (prev_hyphen || next_hyphen)
    {
        return false;
    }
    true
}

#[derive(Debug, Clone)]
struct FlaggedParagraph {
    para_index: usize,
    orig_para: String,
    draft_para: String,
    before_ctx: Option<String>,
    after_ctx: Option<String>,
    reasons: Vec<String>,
    high_severity: bool,
    /// True when the draft itself may be anchored to a bad substitution (e.g. heavy rewrite
    /// or guard rejection) so omitting `<draft>` in thinking mode avoids anchoring.
    avoid_draft_anchor: bool,
}

/// Split text into `(leading, Vec<(body, sep_after)>)` at blank-line (`>= 2` newlines)
/// boundaries, preserving exact separators.
fn split_paragraphs(text: &str) -> (String, Vec<(String, String)>) {
    let mut leading = String::new();
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    leading.push_str(&text[..i]);
    if i >= bytes.len() {
        return (leading, out);
    }

    let mut body_start = i;
    while i < bytes.len() {
        if bytes[i] == b'\n' || bytes[i] == b'\r' {
            let ws_start = i;
            let mut newlines = 0;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                if bytes[i] == b'\n' {
                    newlines += 1;
                }
                i += 1;
            }
            if newlines >= 2 || i >= bytes.len() {
                let body = text[body_start..ws_start].to_owned();
                let sep = text[ws_start..i].to_owned();
                out.push((body, sep));
                body_start = i;
            }
        } else {
            i += 1;
        }
    }
    if body_start < bytes.len() {
        out.push((text[body_start..].to_owned(), String::new()));
    }
    (leading, out)
}

fn join_paragraphs(leading: &str, paras: &[(String, String)]) -> String {
    let mut out = String::from(leading);
    for (body, sep) in paras {
        out.push_str(body);
        out.push_str(sep);
    }
    out
}

fn paragraph_byte_ranges(leading: &str, paras: &[(String, String)]) -> Vec<(usize, usize)> {
    let mut cursor = leading.len();
    let mut ranges = Vec::with_capacity(paras.len());
    for (body, sep) in paras {
        let start = cursor;
        let end = start + body.len();
        ranges.push((start, end));
        cursor = end + sep.len();
    }
    ranges
}

fn collect_flagged_paragraphs(
    original: &str,
    draft_guarded: &str,
    pass1_diff: &DiffResult,
    draft_diagnostics: &[Diagnostic],
    dict: &HashSet<String>,
) -> Vec<FlaggedParagraph> {
    let (orig_lead, orig_paras) = split_paragraphs(original);
    let (draft_lead, draft_paras) = split_paragraphs(draft_guarded);
    if orig_paras.len() != draft_paras.len() || orig_paras.is_empty() {
        // Fallback: treat entire text as one paragraph if paragraph counts diverged.
        let mut reasons = Vec::new();
        let mut high_severity = false;
        let mut avoid_anchor = false;
        for c in &pass1_diff.corrections {
            if c.guard_rejected {
                reasons.push(format!(
                    "First pass introduced a guarded error on {:?} -> {:?}: {}",
                    c.orig,
                    c.replacement,
                    c.warnings.join("; ")
                ));
                high_severity = true;
                avoid_anchor = true;
            } else if c.optional {
                reasons.push(format!(
                    "Meaning-change flag on {:?} -> {:?}",
                    c.orig, c.replacement
                ));
                high_severity = true;
            } else if c.warnings.iter().any(|w| w.contains("Drops substantive")) {
                reasons.push(format!(
                    "Substantive deletion warning on {:?} -> {:?}: {}",
                    c.orig,
                    c.replacement,
                    c.warnings.join("; ")
                ));
                high_severity = true;
            }
        }
        for d in draft_diagnostics
            .iter()
            .filter(|d| is_substantive_residual(d, draft_guarded, dict))
        {
            let span = utf16_slice(draft_guarded, d.start, d.end);
            let suggs: Vec<&str> = d.suggestions.iter().take(3).map(|s| s.replacement.as_str()).collect();
            if d.category == Category::Spelling {
                reasons.push(format!("Possible residual spelling issue: “{span}”"));
            } else if suggs.is_empty() {
                reasons.push(format!("Residual grammar issue on “{span}”: {}", d.message));
            } else {
                reasons.push(format!(
                    "Residual grammar issue on “{span}” (checker suggests {}): {}",
                    suggs.join(" / "),
                    d.message
                ));
            }
        }
        if reasons.is_empty() {
            return Vec::new();
        }
        return vec![FlaggedParagraph {
            para_index: 0,
            orig_para: original.to_owned(),
            draft_para: draft_guarded.to_owned(),
            before_ctx: None,
            after_ctx: None,
            reasons,
            high_severity,
            avoid_draft_anchor: avoid_anchor,
        }];
    }

    let orig_ranges = paragraph_byte_ranges(&orig_lead, &orig_paras);
    let draft_ranges = paragraph_byte_ranges(&draft_lead, &draft_paras);
    let mut flagged = Vec::new();

    for idx in 0..orig_paras.len() {
        let (o_start, o_end) = orig_ranges[idx];
        let (d_start, d_end) = draft_ranges[idx];
        let o_u16_start = byte_to_utf16(original, o_start);
        let o_u16_end = byte_to_utf16(original, o_end);
        let d_u16_start = byte_to_utf16(draft_guarded, d_start);
        let d_u16_end = byte_to_utf16(draft_guarded, d_end);

        let mut reasons = Vec::new();
        let mut high_severity = false;
        let mut avoid_anchor = false;

        // 1. Check Pass 1 corrections in this paragraph for guards, meaning flags, substantive drops, or heavy sentence edits.
        let para_corrs: Vec<_> = pass1_diff
            .corrections
            .iter()
            .filter(|c| c.orig_start >= o_u16_start && c.orig_end <= o_u16_end)
            .collect();

        for c in &para_corrs {
            if c.guard_rejected {
                reasons.push(format!(
                    "First pass failed guard on {:?} -> {:?} ({}); repair cleanly or keep original.",
                    c.orig,
                    c.replacement,
                    c.warnings.join("; ")
                ));
                high_severity = true;
                avoid_anchor = true;
            } else if c.optional {
                reasons.push(format!(
                    "First-pass edit {:?} -> {:?} was flagged as possibly changing meaning; verify or revert.",
                    c.orig, c.replacement
                ));
                high_severity = true;
            } else if c.warnings.iter().any(|w| w.contains("Drops substantive")) {
                reasons.push(format!(
                    "First-pass edit {:?} -> {:?} dropped substantive words ({}); preserve the author's meaning.",
                    c.orig,
                    c.replacement,
                    c.warnings.join("; ")
                ));
                high_severity = true;
            } else if let Some(alt) = &c.alternative {
                reasons.push(format!(
                    "Disagreement on {:?}: first pass chose {:?}, {} suggested {:?}.",
                    c.orig, c.replacement, alt.source, alt.replacement
                ));
            }
        }

        // Check for heavy multi-hunk substitution inside a short sentence (catches double typos like `tithes is a sentincel.`).
        for group in &pass1_diff.groups {
            if group.orig_start < o_u16_start || group.orig_end > o_u16_end {
                continue;
            }
            let group_words = group.orig.split_whitespace().count().max(1);
            let group_corrs: Vec<_> = para_corrs
                .iter()
                .filter(|c| group.correction_ids.contains(&c.id))
                .collect();
            let substantive_changes = group_corrs
                .iter()
                .filter(|c| {
                    matches!(
                        c.category,
                        Category::Spelling | Category::Grammar | Category::Style
                    ) || (c.category == Category::Capitalisation && group_corrs.len() >= 2)
                })
                .count();
            if group_corrs.len() >= 2
                && substantive_changes >= 2
                && (group_corrs.len() * 100 / group_words) >= 35
            {
                reasons.push(format!(
                    "Heavy multi-word edit in sentence {:?}; double-check intended words from surrounding context.",
                    group.orig
                ));
                high_severity = true;
                avoid_anchor = true;
            }
        }

        // 2. Check residual substantive linter diagnostics on the post-guard draft paragraph.
        let mut seen_res = HashSet::new();
        for d in draft_diagnostics.iter().filter(|d| {
            d.start >= d_u16_start
                && d.end <= d_u16_end
                && is_substantive_residual(d, draft_guarded, dict)
        }) {
            let span = utf16_slice(draft_guarded, d.start, d.end);
            let key = (d.category, span.to_lowercase());
            if !seen_res.insert(key) {
                continue;
            }
            let suggs: Vec<&str> = d
                .suggestions
                .iter()
                .take(3)
                .map(|s| s.replacement.as_str())
                .collect();
            if d.category == Category::Spelling {
                reasons.push(format!("Residual spelling check flagged “{span}”."));
            } else if suggs.is_empty() {
                reasons.push(format!(
                    "Residual grammar check flagged “{span}”: {}",
                    d.message
                ));
            } else {
                reasons.push(format!(
                    "Residual grammar check flagged “{span}” (suggestion: {}): {}",
                    suggs.join(" / "),
                    d.message
                ));
            }
        }

        if !reasons.is_empty() {
            let before_ctx = (idx > 0).then(|| {
                chunk::cap_before_context(&draft_paras[idx - 1].0, 100, 2)
            });
            let after_ctx = (idx + 1 < draft_paras.len()).then(|| {
                chunk::cap_after_context(&draft_paras[idx + 1].0, 100, 2)
            });
            flagged.push(FlaggedParagraph {
                para_index: idx,
                orig_para: orig_paras[idx].0.clone(),
                draft_para: draft_paras[idx].0.clone(),
                before_ctx,
                after_ctx,
                reasons,
                high_severity,
                avoid_draft_anchor: avoid_anchor,
            });
        }
    }

    flagged
}

fn build_auditor_system_prompt(context: &str, has_neighbours: bool) -> String {
    let mut prompt = String::from(
        "You are a meticulous UK English copy-editor auditing a first-pass proofread.\n\
         Return ONLY the final corrected text. No preamble, no explanations, no markdown fences.\n\
         You receive <original> (the author's text), <draft> (the first-pass proofread), and optional <notes> listing residual checker findings or flagged edits.\n\
         Your job is strictly to audit and repair:\n\
         1. Fix clear errors that <draft> still missed (typos, real-word confusables, missing words, agreement or tense slips, or places where a typo was miscorrected into the wrong real word in context).\n\
         2. Revert any edit in <draft> that altered the author's meaning, dropped substantive words, broke an intentional fragment or asyndetic list, or altered text inside direct quotations or titles.\n\
         3. Do NOT rephrase, polish, or swap sound words in prose that is already accurate. If <draft> is already accurate, return <draft> unchanged.\n\
         4. Preserve UK English, paragraph breaks, line breaks, em dashes, and quotation style.\n",
    );
    if has_neighbours {
        prompt.push_str(
            "In the user message, <before> and <after>, when present, are read-only neighbouring context. Do not repeat or edit them; return only the audited editable text.\n",
        );
    }
    let ctx = context.trim();
    if !ctx.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(ctx);
        prompt.push('\n');
    }
    prompt
}

fn build_fresh_thinking_system_prompt(context: &str, has_neighbours: bool) -> String {
    let mut prompt = String::from(
        "You are a meticulous UK English copy-editor doing a careful second-look review.\n\
         Return ONLY the corrected editable text. No preamble, no explanations, no markdown fences.\n\
         Read the entire passage (including any later sentences) before choosing your corrections so that ambiguous typos and real-word errors are resolved from full context.\n\
         Fix clear errors of spelling, grammar, punctuation (including missing terminal punctuation on complete sentences), mistyped real words, and awkward or broken constructions.\n\
         Preserve the author's meaning, voice, tone, humour, deliberate repetition, fragments used for effect, lists without a final conjunction, quotations, titles, names, and paragraph breaks.\n\
         Do not polish sound prose or swap sound words for synonyms.\n",
    );
    if has_neighbours {
        prompt.push_str(
            "In the user message, <before> and <after>, when present, are read-only neighbouring context. Do not repeat or edit them; return only the corrected contents of <text>.\n",
        );
    }
    let ctx = context.trim();
    if !ctx.is_empty() {
        prompt.push_str("\nUser rules (highest priority, follow exactly): ");
        prompt.push_str(ctx);
        prompt.push('\n');
    }
    prompt
}

fn build_auditor_user_message(
    orig: &str,
    draft: &str,
    before: Option<&str>,
    after: Option<&str>,
    notes: &[String],
) -> String {
    let mut msg = String::new();
    if let Some(b) = before.filter(|s| !s.trim().is_empty()) {
        msg.push_str("<before>\n");
        msg.push_str(b);
        msg.push_str("\n</before>\n");
    }
    msg.push_str("<original>\n");
    msg.push_str(orig);
    msg.push_str("\n</original>\n<draft>\n");
    msg.push_str(draft);
    msg.push_str("\n</draft>");
    if !notes.is_empty() {
        msg.push_str("\n<notes>\n");
        for note in notes {
            msg.push_str("- ");
            msg.push_str(note);
            msg.push('\n');
        }
        msg.push_str("</notes>");
    }
    if let Some(a) = after.filter(|s| !s.trim().is_empty()) {
        msg.push_str("\n<after>\n");
        msg.push_str(a);
        msg.push_str("\n</after>");
    }
    msg
}

fn build_fresh_user_message(
    orig: &str,
    before: Option<&str>,
    after: Option<&str>,
    notes: &[String],
) -> String {
    let mut msg = String::new();
    if let Some(b) = before.filter(|s| !s.trim().is_empty()) {
        msg.push_str("<before>\n");
        msg.push_str(b);
        msg.push_str("\n</before>\n");
    }
    msg.push_str("<text>\n");
    msg.push_str(orig);
    msg.push_str("\n</text>");
    if !notes.is_empty() {
        msg.push_str("\n<notes>\n");
        for note in notes {
            msg.push_str("- ");
            msg.push_str(note);
            msg.push('\n');
        }
        msg.push_str("</notes>");
    }
    if let Some(a) = after.filter(|s| !s.trim().is_empty()) {
        msg.push_str("\n<after>\n");
        msg.push_str(a);
        msg.push_str("\n</after>");
    }
    msg
}

fn length_drift_ok(input: &str, output: &str) -> bool {
    let a = input.chars().count();
    let b = output.chars().count();
    if a == 0 {
        return true;
    }
    ((b as f64 - a as f64).abs() / a as f64) <= 0.35
}

struct Pass2Outcome {
    guarded_text: String,
    diff: DiffResult,
    pass2_ms: u64,
    llm_calls: usize,
    thinking_calls: usize,
}

#[allow(clippy::too_many_arguments)]
async fn run_pass2(
    strategy: Strategy,
    provider: &Provider,
    model: &str,
    settings: &Settings,
    original: &str,
    orig_diagnostics: &[Diagnostic],
    draft_guarded: &str,
    pass1_diff: &DiffResult,
    draft_diagnostics: &[Diagnostic],
    dict: &HashSet<String>,
) -> Result<Pass2Outcome, String> {
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec.max(120)));
    let started = Instant::now();
    let mut llm_calls = 0usize;
    let mut thinking_calls = 0usize;

    let flagged = collect_flagged_paragraphs(
        original,
        draft_guarded,
        pass1_diff,
        draft_diagnostics,
        dict,
    );

    let (orig_lead, orig_paras) = split_paragraphs(original);
    let (draft_lead, mut draft_paras) = split_paragraphs(draft_guarded);
    let orig_words = original.split_whitespace().count();
    let is_short_single_chunk = orig_words <= 400;

    let raw_final = match strategy {
        Strategy::OptA => {
            // Full auditor pass across all chunks/paragraphs (non-thinking).
            if is_short_single_chunk || orig_paras.len() != draft_paras.len() {
                let notes: Vec<String> = flagged.iter().flat_map(|f| f.reasons.clone()).collect();
                let sys = build_auditor_system_prompt(&settings.context, false);
                let usr = build_auditor_user_message(original, draft_guarded, None, None, &notes);
                let max_tok = ((orig_words as u64) * 4 + 512).clamp(1024, 8192);
                let (reply, _) = call_chat(
                    provider,
                    model,
                    &sys,
                    &usr,
                    0.0,
                    "none",
                    max_tok,
                    timeout,
                )
                .await
                .map_err(|e| e.to_string())?;
                llm_calls += 1;
                if length_drift_ok(original, &reply) {
                    reply
                } else {
                    draft_guarded.to_owned()
                }
            } else {
                // Group paragraphs into ~400-word chunks identically for original & draft.
                let mut i = 0;
                while i < orig_paras.len() {
                    let start = i;
                    let mut words = orig_paras[i].0.split_whitespace().count();
                    let mut end = i;
                    while end + 1 < orig_paras.len() {
                        let next_w = orig_paras[end + 1].0.split_whitespace().count();
                        if words + next_w > 400 {
                            break;
                        }
                        words += next_w;
                        end += 1;
                    }
                    let mut orig_chunk = String::new();
                    let mut draft_chunk = String::new();
                    for k in start..=end {
                        orig_chunk.push_str(&orig_paras[k].0);
                        draft_chunk.push_str(&draft_paras[k].0);
                        if k < end {
                            orig_chunk.push_str(&orig_paras[k].1);
                            draft_chunk.push_str(&draft_paras[k].1);
                        }
                    }
                    let notes: Vec<String> = flagged
                        .iter()
                        .filter(|f| f.para_index >= start && f.para_index <= end)
                        .flat_map(|f| f.reasons.clone())
                        .collect();
                    let before = (start > 0)
                        .then(|| chunk::cap_before_context(&draft_paras[start - 1].0, 100, 2));
                    let after = (end + 1 < draft_paras.len())
                        .then(|| chunk::cap_after_context(&draft_paras[end + 1].0, 100, 2));
                    let sys = build_auditor_system_prompt(
                        &settings.context,
                        before.is_some() || after.is_some(),
                    );
                    let usr = build_auditor_user_message(
                        &orig_chunk,
                        &draft_chunk,
                        before.as_deref(),
                        after.as_deref(),
                        &notes,
                    );
                    let max_tok = ((words as u64) * 4 + 512).clamp(1024, 8192);
                    let (reply, _) = call_chat(
                        provider,
                        model,
                        &sys,
                        &usr,
                        0.0,
                        "none",
                        max_tok,
                        timeout,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    llm_calls += 1;
                    let (_, reply_paras) = split_paragraphs(&reply);
                    if reply_paras.len() == (end - start + 1)
                        && length_drift_ok(&orig_chunk, &reply)
                    {
                        for (offset, (body, _)) in reply_paras.into_iter().enumerate() {
                            draft_paras[start + offset].0 = body;
                        }
                    }
                    i = end + 1;
                }
                let _ = orig_lead;
                join_paragraphs(&draft_lead, &draft_paras)
            }
        }
        Strategy::OptBSent => {
            // Sentence-scoped high-signal targeted Pass 2:
            // Only repairs sentence groups flagged by Stage 5 guards, substantive deletion warnings,
            // or d3:mini meaning-change flags; leaves every untouched sentence byte-identical to Pass 1.
            let by_id: std::collections::HashMap<&str, &proofread_lib::diff::Correction> = pass1_diff
                .corrections
                .iter()
                .map(|c| (c.id.as_str(), c))
                .collect();
            let mut group_replacements: Vec<(usize, usize, String)> = Vec::new();
            for group in &pass1_diff.groups {
                let mut notes = Vec::new();
                for id in &group.correction_ids {
                    let Some(c) = by_id.get(id.as_str()) else {
                        continue;
                    };
                    if c.guard_rejected {
                        notes.push(format!(
                            "First-pass edit {:?} -> {:?} failed a safety check ({}); repair cleanly or revert.",
                            c.orig,
                            c.replacement,
                            c.warnings.join("; ")
                        ));
                    } else if c.optional {
                        notes.push(format!(
                            "First-pass edit {:?} -> {:?} was flagged as possibly changing meaning; verify or revert.",
                            c.orig, c.replacement
                        ));
                    } else if c.warnings.iter().any(|w| w.contains("Drops substantive")) {
                        notes.push(format!(
                            "First-pass edit {:?} -> {:?} dropped substantive words ({}); preserve the author's meaning.",
                            c.orig,
                            c.replacement,
                            c.warnings.join("; ")
                        ));
                    }
                }
                if notes.is_empty() {
                    continue;
                }
                let g_start = utf16_to_byte(original, group.orig_start);
                let g_end = utf16_to_byte(original, group.orig_end);
                // Reconstruct raw Pass 1 draft of this sentence group.
                let mut draft_sent = String::new();
                let mut cursor = g_start;
                for id in &group.correction_ids {
                    let Some(c) = by_id.get(id.as_str()) else {
                        continue;
                    };
                    let cs = utf16_to_byte(original, c.orig_start);
                    let ce = utf16_to_byte(original, c.orig_end);
                    if cs < cursor || ce < cs || ce > g_end {
                        continue;
                    }
                    draft_sent.push_str(&original[cursor..cs]);
                    draft_sent.push_str(&c.replacement);
                    cursor = ce;
                }
                if cursor <= g_end {
                    draft_sent.push_str(&original[cursor..g_end]);
                }
                let before_raw = &original[..g_start];
                let after_raw = &original[g_end..];
                let before_ctx = Some(chunk::cap_before_context(before_raw, 80, 2))
                    .filter(|s| !s.is_empty());
                let after_ctx = Some(chunk::cap_after_context(after_raw, 80, 2))
                    .filter(|s| !s.is_empty());
                let sys = build_auditor_system_prompt(
                    &settings.context,
                    before_ctx.is_some() || after_ctx.is_some(),
                );
                let usr = build_auditor_user_message(
                    &group.orig,
                    &draft_sent,
                    before_ctx.as_deref(),
                    after_ctx.as_deref(),
                    &notes,
                );
                let s_words = group.orig.split_whitespace().count() as u64;
                let max_tok = (s_words * 4 + 256).clamp(512, 2048);
                let (reply, _) =
                    call_chat(provider, model, &sys, &usr, 0.0, "none", max_tok, timeout)
                        .await
                        .map_err(|e| e.to_string())?;
                llm_calls += 1;
                if !reply.contains("\n\n") && length_drift_ok(&group.orig, &reply) {
                    group_replacements.push((g_start, g_end, reply));
                }
            }
            if group_replacements.is_empty() {
                draft_guarded.to_owned()
            } else {
                // Splice repaired sentences + non-overlapping accepted Pass 1 hunks over `original`.
                let mut edits: Vec<(usize, usize, String)> = group_replacements.clone();
                for c in &pass1_diff.corrections {
                    if c.protected || c.guard_rejected || c.optional {
                        continue;
                    }
                    let cs = utf16_to_byte(original, c.orig_start);
                    let ce = utf16_to_byte(original, c.orig_end);
                    let overlaps = group_replacements
                        .iter()
                        .any(|&(gs, ge, _)| cs < ge && gs < ce || (cs == ce && gs <= cs && cs <= ge));
                    if !overlaps {
                        edits.push((cs, ce, c.replacement.clone()));
                    }
                }
                edits.sort_by_key(|(s, e, _)| (*s, *e));
                let mut out = String::with_capacity(original.len());
                let mut cursor = 0usize;
                for (s, e, repl) in edits {
                    if s < cursor || e < s || e > original.len() {
                        continue;
                    }
                    out.push_str(&original[cursor..s]);
                    out.push_str(&repl);
                    cursor = e;
                }
                out.push_str(&original[cursor..]);
                out
            }
        }
        Strategy::OptBFast | Strategy::OptBThink => {
            let use_think = strategy == Strategy::OptBThink;
            if flagged.is_empty() {
                draft_guarded.to_owned()
            } else if orig_paras.len() != draft_paras.len() {
                let notes: Vec<String> = flagged.iter().flat_map(|f| f.reasons.clone()).collect();
                let avoid_anchor = flagged.iter().any(|f| f.avoid_draft_anchor);
                let (sys, usr) = if use_think && avoid_anchor {
                    (
                        build_fresh_thinking_system_prompt(&settings.context, false),
                        build_fresh_user_message(original, None, None, &notes),
                    )
                } else {
                    (
                        build_auditor_system_prompt(&settings.context, false),
                        build_auditor_user_message(original, draft_guarded, None, None, &notes),
                    )
                };
                let effort = if use_think { "low" } else { "none" };
                let max_tok = if use_think { 2048 } else { 1536 };
                let (reply, _) =
                    call_chat(provider, model, &sys, &usr, 0.0, effort, max_tok, timeout)
                        .await
                        .map_err(|e| e.to_string())?;
                llm_calls += 1;
                if use_think {
                    thinking_calls += 1;
                }
                if length_drift_ok(original, &reply) {
                    reply
                } else {
                    draft_guarded.to_owned()
                }
            } else {
                for item in &flagged {
                    let has_nb = item.before_ctx.is_some() || item.after_ctx.is_some();
                    let (sys, usr) = if use_think && item.avoid_draft_anchor {
                        (
                            build_fresh_thinking_system_prompt(&settings.context, has_nb),
                            build_fresh_user_message(
                                &item.orig_para,
                                item.before_ctx.as_deref(),
                                item.after_ctx.as_deref(),
                                &item.reasons,
                            ),
                        )
                    } else {
                        (
                            build_auditor_system_prompt(&settings.context, has_nb),
                            build_auditor_user_message(
                                &item.orig_para,
                                &item.draft_para,
                                item.before_ctx.as_deref(),
                                item.after_ctx.as_deref(),
                                &item.reasons,
                            ),
                        )
                    };
                    let effort = if use_think { "low" } else { "none" };
                    let p_words = item.orig_para.split_whitespace().count() as u64;
                    let max_tok = if use_think {
                        (p_words * 4 + 1536).clamp(2048, 4096)
                    } else {
                        (p_words * 4 + 512).clamp(1024, 4096)
                    };
                    let (reply, _) =
                        call_chat(provider, model, &sys, &usr, 0.0, effort, max_tok, timeout)
                            .await
                            .map_err(|e| e.to_string())?;
                    llm_calls += 1;
                    if use_think {
                        thinking_calls += 1;
                    }
                    if length_drift_ok(&item.orig_para, &reply) {
                        draft_paras[item.para_index].0 = reply;
                    }
                }
                join_paragraphs(&draft_lead, &draft_paras)
            }
        }
        Strategy::OptCHybrid => {
            if flagged.is_empty() {
                draft_guarded.to_owned()
            } else if is_short_single_chunk
                && orig_words <= 150
                && flagged.iter().any(|f| f.avoid_draft_anchor)
            {
                // Short flagged draft with potential miscorrection / guard failure:
                // run one clean thinking pass over the whole original text (no bad draft anchor!).
                let sys = build_fresh_thinking_system_prompt(&settings.context, false);
                let usr = build_fresh_user_message(original, None, None, &[]);
                let (reply, _) =
                    call_chat(provider, model, &sys, &usr, 0.0, "low", 2048, timeout)
                        .await
                        .map_err(|e| e.to_string())?;
                llm_calls += 1;
                thinking_calls += 1;
                if length_drift_ok(original, &reply) {
                    reply
                } else {
                    draft_guarded.to_owned()
                }
            } else if orig_paras.len() != draft_paras.len() {
                let notes: Vec<String> = flagged.iter().flat_map(|f| f.reasons.clone()).collect();
                let sys = build_auditor_system_prompt(&settings.context, false);
                let usr = build_auditor_user_message(original, draft_guarded, None, None, &notes);
                let (reply, _) =
                    call_chat(provider, model, &sys, &usr, 0.0, "none", 2048, timeout)
                        .await
                        .map_err(|e| e.to_string())?;
                llm_calls += 1;
                if length_drift_ok(original, &reply) {
                    reply
                } else {
                    draft_guarded.to_owned()
                }
            } else {
                // Targeted paragraph repair:
                // - High-severity flags (guard rejection, substantive deletion, meaning-change) -> thinking
                // - Simple residual linter misses -> fast non-thinking auditor
                for item in &flagged {
                    let has_nb = item.before_ctx.is_some() || item.after_ctx.is_some();
                    let use_think = item.high_severity;
                    let (sys, usr) = if use_think && item.avoid_draft_anchor {
                        (
                            build_fresh_thinking_system_prompt(&settings.context, has_nb),
                            build_fresh_user_message(
                                &item.orig_para,
                                item.before_ctx.as_deref(),
                                item.after_ctx.as_deref(),
                                &item.reasons,
                            ),
                        )
                    } else {
                        (
                            build_auditor_system_prompt(&settings.context, has_nb),
                            build_auditor_user_message(
                                &item.orig_para,
                                &item.draft_para,
                                item.before_ctx.as_deref(),
                                item.after_ctx.as_deref(),
                                &item.reasons,
                            ),
                        )
                    };
                    let effort = if use_think { "low" } else { "none" };
                    let p_words = item.orig_para.split_whitespace().count() as u64;
                    let max_tok = if use_think {
                        (p_words * 4 + 1536).clamp(2048, 4096)
                    } else {
                        (p_words * 4 + 512).clamp(1024, 4096)
                    };
                    let (reply, _) =
                        call_chat(provider, model, &sys, &usr, 0.0, effort, max_tok, timeout)
                            .await
                            .map_err(|e| e.to_string())?;
                    llm_calls += 1;
                    if use_think {
                        thinking_calls += 1;
                    }
                    if length_drift_ok(&item.orig_para, &reply) {
                        draft_paras[item.para_index].0 = reply;
                    }
                }
                join_paragraphs(&draft_lead, &draft_paras)
            }
        }
    };

    // Final Stage C diff + Stage E verification on the Pass 2 output.
    let mut final_diff = diff_corrections(original, &raw_final, orig_diagnostics);
    if let Ok(config_dir) = settings::config_dir() {
        let final_diags = lint::lint_text_async_with_timeout(
            &config_dir,
            &raw_final,
            settings,
            LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
        )
        .await
        .diagnostics;
        proofread_lib::diff::attach_verification_warnings(
            original,
            &raw_final,
            orig_diagnostics,
            &final_diags,
            &mut final_diff.corrections,
        );
    }
    let guarded_text = post_guard_output(original, &final_diff);

    Ok(Pass2Outcome {
        guarded_text,
        diff: final_diff,
        pass2_ms: started.elapsed().as_millis() as u64,
        llm_calls,
        thinking_calls,
    })
}

fn load_cached_pass1(case_id: &str) -> Option<String> {
    let root = repo_root();
    let p1_dir = root.join("samples/eval/out/stage7-p1-long");
    let s7_dir = root.join("samples/eval/out/stage7-long");
    let candidates = [
        p1_dir.join(format!("{case_id}.run1.txt")),
        s7_dir.join(format!("{case_id}.run1.txt")),
    ];
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            return Some(text);
        }
    }
    None
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let short_only = args.iter().any(|a| a == "--short-only");
    let long_only = args.iter().any(|a| a == "--long-only");
    let use_cached_p1 = args.iter().any(|a| a == "--use-cached-p1");
    let case_filter: Option<BTreeSet<String>> = args
        .iter()
        .position(|a| a == "--cases")
        .and_then(|i| args.get(i + 1))
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        });
    let strategies: Vec<Strategy> = args
        .iter()
        .position(|a| a == "--strategies")
        .and_then(|i| args.get(i + 1))
        .map(|raw| raw.split(',').filter_map(Strategy::parse).collect())
        .filter(|v: &Vec<Strategy>| !v.is_empty())
        .unwrap_or_else(|| {
            vec![
                Strategy::OptA,
                Strategy::OptBFast,
                Strategy::OptBThink,
                Strategy::OptCHybrid,
            ]
        });

    let config_dir = settings::config_dir().expect("config dir");
    let mut settings = settings::load_settings(&config_dir).expect("load settings");
    // Ensure LanguageTool is enabled if local server is up.
    if !settings.languagetool.enabled {
        let probe = proofread_lib::lint::languagetool::probe_endpoint(
            &settings.languagetool.base_url,
            Duration::from_secs(3),
        )
        .await;
        if probe.ok {
            settings.languagetool.enabled = true;
            eprintln!("Enabled local LanguageTool for benchmark ({})", probe.software.unwrap_or_default());
        }
    }

    let provider = Provider::find(&settings.providers, &settings.provider)
        .cloned()
        .expect("configured provider");
    let model = settings.model.trim().to_owned();
    assert!(!model.is_empty(), "no model configured in settings.json");

    let dict: HashSet<String> = dictionary::load_dictionary(&config_dir)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.to_lowercase())
        .collect();

    let out_dir = repo_root().join("experiments/out/stage10_pass2");
    fs::create_dir_all(&out_dir).expect("create out dir");

    let mut report = String::new();
    let _ = writeln!(report, "# Stage 10 Pass 2 benchmark\n");
    let _ = writeln!(report, "- Model: `{model}` on `{}` (`{}`)", provider.id, provider.base_url);
    let _ = writeln!(
        report,
        "- Linters: Harper={}, Vale={}, LanguageTool={}",
        settings.enable_harper, settings.enable_vale, settings.languagetool.enabled
    );
    let _ = writeln!(
        report,
        "- Decision model: enabled={}, model=`{}`\n",
        settings.decision_model.enabled, settings.decision_model.model
    );

    if !long_only {
        println!("=== Short cases ({} cases) ===", SHORT_CASES.len());
        let mut short_settings = settings.clone();
        short_settings.context.clear();

        let _ = writeln!(report, "## Short cases\n");
        let mut header = String::from("| Case | Pass 1 (guarded) | Flagged |");
        let mut sep = String::from("| --- | --- | --- |");
        for s in &strategies {
            let _ = write!(header, " {} |", s.label());
            sep.push_str(" --- |");
        }
        let _ = writeln!(report, "{header}");
        let _ = writeln!(report, "{sep}");

        let mut p1_pass = 0usize;
        let mut strat_pass = vec![0usize; strategies.len()];
        let mut strat_ms = vec![0u64; strategies.len()];
        let mut strat_calls = vec![0usize; strategies.len()];
        let mut strat_think = vec![0usize; strategies.len()];
        let mut total_short = 0usize;

        for case in SHORT_CASES {
            if let Some(ref f) = case_filter
                && !f.contains(case.id)
            {
                continue;
            }
            total_short += 1;
            print!("  [{}] Pass 1 ... ", case.id);
            let cancel = CancellationToken::new();
            let p1_started = Instant::now();
            let p1 = proofread_lib::commands::proofread_text(
                &provider,
                &model,
                &short_settings,
                case.input,
                1,
                &cancel,
                &mut |_| {},
            )
            .await
            .expect("pass 1");
            let p1_ms = p1_started.elapsed().as_millis() as u64;
            let p1_guarded = post_guard_output(case.input, &p1.diff);
            let p1_ok = case.expectation.matches(case.input, &p1_guarded);
            if p1_ok {
                p1_pass += 1;
            }
            println!(
                "{} in {:.1}s -> {:?}",
                if p1_ok { "PASS" } else { "FAIL" },
                p1_ms as f64 / 1000.0,
                p1_guarded
            );

            let draft_diags = lint::lint_text_async_with_timeout(
                &config_dir,
                &p1_guarded,
                &short_settings,
                LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
            )
            .await
            .diagnostics;

            let flagged = collect_flagged_paragraphs(
                case.input,
                &p1_guarded,
                &p1.diff,
                &draft_diags,
                &dict,
            );
            let flag_summary = if flagged.is_empty() {
                "none".to_owned()
            } else {
                let hi = flagged.iter().any(|f| f.high_severity);
                format!(
                    "{} ({})",
                    flagged[0].reasons.len(),
                    if hi { "high" } else { "lint" }
                )
            };

            let mut row = format!(
                "| `{}` | {} ({:.1}s) | {} |",
                case.id,
                if p1_ok { "PASS" } else { "FAIL" },
                p1_ms as f64 / 1000.0,
                flag_summary
            );

            for (s_idx, &strategy) in strategies.iter().enumerate() {
                print!("    {} ... ", strategy.id());
                match run_pass2(
                    strategy,
                    &provider,
                    &model,
                    &short_settings,
                    case.input,
                    &p1.diagnostics,
                    &p1_guarded,
                    &p1.diff,
                    &draft_diags,
                    &dict,
                )
                .await
                {
                    Ok(res) => {
                        let ok = case.expectation.matches(case.input, &res.guarded_text);
                        if ok {
                            strat_pass[s_idx] += 1;
                        }
                        strat_ms[s_idx] += res.pass2_ms;
                        strat_calls[s_idx] += res.llm_calls;
                        strat_think[s_idx] += res.thinking_calls;
                        println!(
                            "{} in {:.1}s ({} calls, {} think) -> {:?}",
                            if ok { "PASS" } else { "FAIL" },
                            res.pass2_ms as f64 / 1000.0,
                            res.llm_calls,
                            res.thinking_calls,
                            res.guarded_text
                        );
                        let _ = write!(
                            row,
                            " {} ({:.1}s, {}c) |",
                            if ok { "PASS" } else { "FAIL" },
                            res.pass2_ms as f64 / 1000.0,
                            res.llm_calls
                        );
                    }
                    Err(err) => {
                        println!("ERROR -> {err}");
                        let _ = write!(row, " ERROR |");
                    }
                }
            }
            let _ = writeln!(report, "{row}");
        }

        let _ = writeln!(report, "\nShort totals ({total_short} cases):");
        let _ = writeln!(report, "- Pass 1 (guarded): **{p1_pass}/{total_short}**");
        for (idx, s) in strategies.iter().enumerate() {
            let _ = writeln!(
                report,
                "- {}: **{}/{total_short}** (Pass 2 total {:.1}s, {} LLM calls, {} thinking calls)",
                s.label(),
                strat_pass[idx],
                strat_ms[idx] as f64 / 1000.0,
                strat_calls[idx],
                strat_think[idx]
            );
        }
        let _ = writeln!(report);
    }

    if !short_only {
        println!("\n=== Long samples ===");
        let eval_dir = repo_root().join("samples/eval");
        let long_ids = ["aif", "gadfly", "cheese", "spoon", "essay"];
        let _ = writeln!(report, "## Long cases\n");

        for id in long_ids {
            if let Some(ref f) = case_filter
                && !f.contains(id)
            {
                continue;
            }
            let path = eval_dir.join(format!("{id}.txt"));
            let original = fs::read_to_string(&path).expect("read long sample");
            let reference = fs::read_to_string(eval_dir.join(format!("{id}.kagi2.txt")))
                .ok()
                .or_else(|| fs::read_to_string(eval_dir.join(format!("{id}.kagi.txt"))).ok());

            println!("\n--- {id}.txt ---");
            let orig_diags = lint::lint_text_async_with_timeout(
                &config_dir,
                &original,
                &settings,
                LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
            )
            .await
            .diagnostics;

            let (p1_raw, p1_ms) = if use_cached_p1 {
                if let Some(cached) = load_cached_pass1(id) {
                    println!("  Pass 1: loaded cached Stage 7 output ({} bytes)", cached.len());
                    (cached, 0u64)
                } else {
                    let cancel = CancellationToken::new();
                    let started = Instant::now();
                    let p1 = proofread_lib::commands::proofread_text(
                        &provider,
                        &model,
                        &settings,
                        &original,
                        1,
                        &cancel,
                        &mut |_| {},
                    )
                    .await
                    .expect("pass 1");
                    (p1.corrected, started.elapsed().as_millis() as u64)
                }
            } else {
                let cancel = CancellationToken::new();
                let started = Instant::now();
                let p1 = proofread_lib::commands::proofread_text(
                    &provider,
                    &model,
                    &settings,
                    &original,
                    1,
                    &cancel,
                    &mut |_| {},
                )
                .await
                .expect("pass 1");
                (p1.corrected, started.elapsed().as_millis() as u64)
            };

            let mut p1_diff = diff_corrections(&original, &p1_raw, &orig_diags);
            let p1_raw_diags = lint::lint_text_async_with_timeout(
                &config_dir,
                &p1_raw,
                &settings,
                LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
            )
            .await
            .diagnostics;
            proofread_lib::diff::attach_verification_warnings(
                &original,
                &p1_raw,
                &orig_diags,
                &p1_raw_diags,
                &mut p1_diff.corrections,
            );

            // Optional d3:mini meaning-change + disagreement check before Pass 2!
            if settings.decision_model.enabled
                && !settings.decision_model.model.trim().is_empty()
                && let Some(dec_provider) =
                    Provider::find(&settings.providers, &settings.decision_model.provider)
            {
                let cancel = CancellationToken::new();
                if let Ok(res) = decision::check_optional_corrections_detailed(
                    dec_provider,
                    &settings.decision_model.model,
                    &original,
                    &p1_diff,
                    &orig_diags,
                    Duration::from_secs(60),
                    &cancel,
                    |_, _| {},
                )
                .await
                {
                    p1_diff = res.updated;
                }
                if settings.decision_model.adjudicate_disagreements {
                    let dict_vec: Vec<String> = dict.iter().cloned().collect();
                    if let Ok(res) = decision::adjudicate_disagreements_detailed(
                        dec_provider,
                        &settings.decision_model.model,
                        &original,
                        &p1_diff,
                        &orig_diags,
                        &dict_vec,
                        Duration::from_secs(60),
                        &cancel,
                        |_, _| {},
                    )
                    .await
                    {
                        p1_diff = res.updated;
                    }
                }
            }

            let p1_guarded = post_guard_output(&original, &p1_diff);
            let draft_diags = lint::lint_text_async_with_timeout(
                &config_dir,
                &p1_guarded,
                &settings,
                LANGUAGETOOL_PROOFREAD_TIMEOUT_SECS,
            )
            .await
            .diagnostics;

            let flagged = collect_flagged_paragraphs(
                &original,
                &p1_guarded,
                &p1_diff,
                &draft_diags,
                &dict,
            );
            println!(
                "  Flagged paragraphs for Pass 2: {} (high severity: {})",
                flagged.len(),
                flagged.iter().filter(|f| f.high_severity).count()
            );
            for f in &flagged {
                println!(
                    "    para {} [{}]: {}",
                    f.para_index,
                    if f.high_severity { "HIGH" } else { "lint" },
                    f.reasons.join(" | ")
                );
            }

            let p1_eval = evaluate_long_case(&original, &p1_guarded, reference.as_deref());
            let _ = writeln!(report, "### `{id}.txt`\n");
            let _ = writeln!(
                report,
                "| Variant | Sent. changed | Kagi2 overlap | Para lost | Corrections (applied/prot/guard) | Pass 2 time | Calls (think) | Delta vs P1 |"
            );
            let _ = writeln!(
                report,
                "| --- | --- | --- | --- | --- | --- | --- | --- |"
            );
            let p1_overlap = p1_eval
                .reference_overlap()
                .map(|o| format!("{}/{}", o.shared, o.reference_changed))
                .unwrap_or_else(|| "n/a".to_owned());
            let p1_applied = p1_diff
                .corrections
                .iter()
                .filter(|c| !c.protected && !c.guard_rejected && !c.optional)
                .count();
            let p1_prot = p1_diff.corrections.iter().filter(|c| c.protected).count();
            let p1_guard = p1_diff.corrections.iter().filter(|c| c.guard_rejected).count();
            let _ = writeln!(
                report,
                "| Pass 1 (guarded) | {}/{} | {} | {} | {} ({}/{}/{}) | {:.1}s (P1) | - | baseline |",
                p1_eval.sentences.changed_count(),
                p1_eval.sentences.original_sentences,
                p1_overlap,
                p1_eval.paragraphs.lost,
                p1_diff.corrections.len(),
                p1_applied,
                p1_prot,
                p1_guard,
                p1_ms as f64 / 1000.0
            );

            for &strategy in &strategies {
                print!("  Running {} ... ", strategy.id());
                let res = run_pass2(
                    strategy,
                    &provider,
                    &model,
                    &settings,
                    &original,
                    &orig_diags,
                    &p1_guarded,
                    &p1_diff,
                    &draft_diags,
                    &dict,
                )
                .await
                .expect("pass 2");
                let eval = evaluate_long_case(&original, &res.guarded_text, reference.as_deref());
                let delta_sent = compare_sentences(&p1_guarded, &res.guarded_text).changed_count();
                let overlap = eval
                    .reference_overlap()
                    .map(|o| format!("{}/{}", o.shared, o.reference_changed))
                    .unwrap_or_else(|| "n/a".to_owned());
                let applied = res
                    .diff
                    .corrections
                    .iter()
                    .filter(|c| !c.protected && !c.guard_rejected && !c.optional)
                    .count();
                let prot = res.diff.corrections.iter().filter(|c| c.protected).count();
                let guard = res
                    .diff
                    .corrections
                    .iter()
                    .filter(|c| c.guard_rejected)
                    .count();
                println!(
                    "done in {:.1}s ({} calls, {} think) — {}/{} sent changed, {} sent delta vs P1, {} corr ({}/{}/{})",
                    res.pass2_ms as f64 / 1000.0,
                    res.llm_calls,
                    res.thinking_calls,
                    eval.sentences.changed_count(),
                    eval.sentences.original_sentences,
                    delta_sent,
                    res.diff.corrections.len(),
                    applied,
                    prot,
                    guard
                );
                let out_path = out_dir.join(format!("{id}.{}.guarded.txt", strategy.id()));
                let _ = fs::write(&out_path, &res.guarded_text);
                // Write diff between Pass 1 guarded and Pass 2 guarded for quick inspection.
                let delta_diff = diff_corrections(&p1_guarded, &res.guarded_text, &[]);
                let delta_path = out_dir.join(format!("{id}.{}.vs_p1.txt", strategy.id()));
                let mut delta_log = String::new();
                for c in &delta_diff.corrections {
                    let _ = writeln!(delta_log, "- {:?} -> {:?}", c.orig, c.replacement);
                }
                let _ = fs::write(&delta_path, delta_log);

                let _ = writeln!(
                    report,
                    "| {} | {}/{} | {} | {} | {} ({}/{}/{}) | {:.1}s | {} ({}) | {} sent |",
                    strategy.label(),
                    eval.sentences.changed_count(),
                    eval.sentences.original_sentences,
                    overlap,
                    eval.paragraphs.lost,
                    res.diff.corrections.len(),
                    applied,
                    prot,
                    guard,
                    res.pass2_ms as f64 / 1000.0,
                    res.llm_calls,
                    res.thinking_calls,
                    delta_sent
                );
            }
            let _ = writeln!(report);
        }
    }

    let report_path = out_dir.join("report.md");
    fs::write(&report_path, &report).expect("write report");
    println!("\nWrote report to {}", report_path.display());
}
