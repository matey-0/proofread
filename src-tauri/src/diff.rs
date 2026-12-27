//! Stage C: word-level diff, hunk grouping and accept/reject state handling.
//!
//! Offsets stored in [`Correction`] are UTF-16 code unit offsets into the
//! original text, matching CodeMirror and the rest of the Rust/JS boundary.
//! The diff is typography-insensitive: curly and straight quotes/apostrophes
//! and the common dashes compare equal, and pure CRLF/LF line-ending
//! differences are ignored. Equal tokens keep the original glyphs when the
//! output is rebuilt.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffOp, capture_diff_slices};
use ts_rs::TS;

use crate::lint::{
    Category, Diagnostic, DiagnosticSource, Severity as DiagnosticSeverity,
};
use crate::offsets::{byte_to_utf16, utf16_to_byte};
use crate::presets::CorrectionLevel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum CorrectionSeverity {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "types.ts", rename_all = "lowercase")]
pub enum CorrectionState {
    Pending,
    Accepted,
    Rejected,
}

/// One replacement the linters offered for a span. `Basic`-mode correction
/// cards show these so a different suggestion can be picked from the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct SuggestionOption {
    pub label: String,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct Correction {
    pub id: String,
    pub orig_start: usize,
    pub orig_end: usize,
    pub orig: String,
    pub replacement: String,
    pub category: Category,
    pub severity: CorrectionSeverity,
    pub explanation: Option<String>,
    /// Linter diagnostics behind this correction, in preference order. The
    /// first replacement equals the linter's top suggestion. `None` for
    /// corrections produced by diffing LLM output.
    #[serde(default)]
    pub suggestions: Vec<SuggestionOption>,
    /// True when the correction carries no text change: the linter flagged
    /// the span but offered nothing to apply, so it shows as "needs review".
    #[serde(default)]
    pub needs_review: bool,
    /// True when the optional decision check judged the change unnecessary:
    /// the UI starts the card rejected and tags it "optional".
    #[serde(default)]
    pub optional: bool,
    /// New linter diagnostics found on the corrected text (Best mode
    /// verification). Each string is the linter's message.
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct DiffResult {
    pub corrections: Vec<Correction>,
    pub added_words: usize,
    pub removed_words: usize,
}

/// A correction built from linter diagnostics with no LLM involved.
///
/// `needs_review` cards carry an empty replacement: the linter flagged the
/// span but offered nothing to apply, so accepting does not change the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "types.ts", rename_all = "camelCase")]
pub struct LintCorrection {
    pub id: String,
    pub orig_start: usize,
    pub orig_end: usize,
    pub orig: String,
    pub replacement: String,
    pub category: Category,
    pub severity: CorrectionSeverity,
    pub explanation: String,
    pub needs_review: bool,
    pub suggestions: Vec<SuggestionOption>,
}

/// Largest edit distance (in characters) between a spelling diagnostic's
/// flagged text and its top suggestion that still counts as a trustworthy
/// fix. Suggestions further from the word are treated as doubtful and the
/// diagnostic is listed without being auto-applied.
pub const MAX_SPELLING_EDIT_DISTANCE: usize = 3;

fn edit_distance_chars(a: &[char], b: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        current[0] = i;
        for j in 1..=b.len() {
            let substitution = previous[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            current[j] = substitution.min(previous[j] + 1).min(current[j - 1] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    edit_distance_chars(&a, &b)
}

fn spans_overlap(a_start: usize, a_end: usize, b_start: usize, b_end: usize) -> bool {
    if a_start == a_end {
        b_start <= a_start && a_start < b_end
    } else if b_start == b_end {
        a_start <= b_start && b_start < a_end
    } else {
        a_start < b_end && b_start < a_end
    }
}

fn suggestion_options(diagnostic: &Diagnostic) -> Vec<SuggestionOption> {
    diagnostic
        .suggestions
        .iter()
        .map(|suggestion| SuggestionOption {
            label: suggestion.label.clone(),
            replacement: suggestion.replacement.clone(),
        })
        .collect()
}

/// Pick the replacement a diagnostic should auto-apply, or `None` when it
/// must only be listed ("needs review" or doubtful spelling).
fn auto_replacement(
    diagnostic: &Diagnostic,
    flagged: &str,
) -> Option<String> {
    let suggestions = suggestion_options(diagnostic);
    let top = suggestions.first()?;
    if diagnostic.category == Category::Spelling && top.replacement != flagged {
        let distance = edit_distance(flagged, &top.replacement);
        if distance > MAX_SPELLING_EDIT_DISTANCE {
            return None;
        }
    }
    Some(top.replacement.clone())
}

/// Harper beats Vale when two fixes overlap.
fn correction_priority(source: DiagnosticSource) -> u8 {
    match source {
        DiagnosticSource::Harper => 0,
        DiagnosticSource::Vale => 1,
    }
}

/// Category precedence when more than one diagnostic covers the same span.
/// Substantive spelling/grammar findings outrank surface-level capitalisation
/// and punctuation hints.
fn category_priority(category: Category) -> u8 {
    match category {
        Category::Spelling => 0,
        Category::Grammar => 1,
        Category::Capitalisation => 2,
        Category::Punctuation => 3,
        Category::Style => 4,
    }
}

fn diagnostic_rank(diagnostic: &Diagnostic) -> (u8, u8) {
    (
        correction_priority(diagnostic.source),
        category_priority(diagnostic.category),
    )
}

fn best_diagnostic<'a, I>(diagnostics: I) -> Option<&'a Diagnostic>
where
    I: IntoIterator<Item = &'a Diagnostic>,
{
    diagnostics.into_iter().min_by_key(|diagnostic| {
        (
            diagnostic_rank(diagnostic),
            std::cmp::Reverse(diagnostic.end),
            diagnostic.start,
        )
    })
}

fn correction_severity(diagnostic: &Diagnostic) -> CorrectionSeverity {
    match diagnostic.severity {
        DiagnosticSeverity::Error => CorrectionSeverity::High,
        DiagnosticSeverity::Warning => base_severity_for(diagnostic.category),
        DiagnosticSeverity::Suggestion => CorrectionSeverity::Low,
    }
}

fn needs_review_message(diagnostic: &Diagnostic) -> String {
    if diagnostic.message.trim().is_empty() {
        "The linter flagged this; no suggestion was offered.".to_owned()
    } else {
        diagnostic.message.clone()
    }
}

fn lint_correction(
    id: String,
    diagnostic: &Diagnostic,
    flagged: String,
    replacement: String,
    explanation: String,
    suggestions: Vec<SuggestionOption>,
    needs_review: bool,
) -> LintCorrection {
    LintCorrection {
        id,
        orig_start: diagnostic.start,
        orig_end: diagnostic.end,
        orig: flagged,
        replacement,
        category: diagnostic.category,
        severity: correction_severity(diagnostic),
        explanation,
        needs_review,
        suggestions,
    }
}

/// Build Basic-mode corrections from Harper and Vale diagnostics without any
/// LLM.
///
/// Policy: spelling, grammar, punctuation and capitalisation diagnostics with
/// a concrete suggestion auto-apply its top suggestion; diagnostics with no
/// suggestion (or spelling suggestions that are a large edit away from the
/// flagged word) become "needs review" corrections; style advice is never
/// auto-applied and is returned separately for the Style tab. Overlapping
/// corrections keep one only — Harper beats Vale even when Vale starts first
/// — so the returned corrections cover disjoint spans in document order:
/// rejecting all of them yields the original text byte-for-byte.
///
/// Returns `(corrections, style_advice)`.
pub fn build_lint_corrections(
    original: &str,
    diagnostics: &[Diagnostic],
) -> (Vec<LintCorrection>, Vec<LintCorrection>) {
    // Group overlapping non-style diagnostics on the same span into one card,
    // keeping the highest-ranking diagnostic's category and explanation while
    // merging all of their suggestions. Style advice is listed separately and
    // never blocks a concrete fix.
    let mut order: Vec<usize> = (0..diagnostics.len()).collect();
    order.sort_by(|&a, &b| {
        let da = &diagnostics[a];
        let db = &diagnostics[b];
        diagnostic_rank(da)
            .cmp(&diagnostic_rank(db))
            .then_with(|| da.start.cmp(&db.start))
            .then_with(|| db.end.cmp(&da.end))
            .then_with(|| a.cmp(&b))
    });

    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut style_advice: Vec<LintCorrection> = Vec::new();

    for index in order {
        let diagnostic = &diagnostics[index];
        if diagnostic.start >= diagnostic.end {
            continue;
        }
        if diagnostic.category == Category::Style {
            let id = format!("lint-{}", index + 1);
            let flagged = utf16_slice(original, diagnostic.start, diagnostic.end);
            style_advice.push(lint_correction(
                id,
                diagnostic,
                flagged,
                String::new(),
                needs_review_message(diagnostic),
                suggestion_options(diagnostic),
                true,
            ));
            continue;
        }
        if let Some(group) = groups.iter_mut().find(|group| {
            group.iter().any(|&other| {
                spans_overlap(
                    diagnostics[other].start,
                    diagnostics[other].end,
                    diagnostic.start,
                    diagnostic.end,
                )
            })
        }) {
            group.push(index);
        } else {
            groups.push(vec![index]);
        }
    }

    let mut corrections: Vec<LintCorrection> = Vec::new();
    for group in groups {
        let primary_index = *group
            .iter()
            .min_by_key(|&&index| {
                (
                    diagnostic_rank(&diagnostics[index]),
                    std::cmp::Reverse(diagnostics[index].end),
                    index,
                )
            })
            .expect("group is non-empty");
        let diagnostic = &diagnostics[primary_index];
        let id = format!("lint-{}", primary_index + 1);
        let flagged = utf16_slice(original, diagnostic.start, diagnostic.end);

        let has_substantive = group.iter().any(|&index| {
            matches!(
                diagnostics[index].category,
                Category::Spelling | Category::Grammar
            )
        });
        let mut suggestions: Vec<SuggestionOption> = Vec::new();
        let mut replacement: Option<String> = None;
        let mut by_rank: Vec<usize> = group.clone();
        by_rank.sort_by_key(|&index| {
            (
                diagnostic_rank(&diagnostics[index]),
                std::cmp::Reverse(diagnostics[index].end),
                index,
            )
        });
        for &index in &by_rank {
            let member = &diagnostics[index];
            // A bare capitalisation or punctuation hint on a word flagged as
            // misspelled is never a valid fix.
            if has_substantive
                && !matches!(
                    member.category,
                    Category::Spelling | Category::Grammar
                )
            {
                continue;
            }
            if replacement.is_none() {
                replacement = auto_replacement(member, &flagged);
            }
            for option in suggestion_options(member) {
                if !suggestions.iter().any(|existing| {
                    existing.replacement == option.replacement && existing.label == option.label
                }) {
                    suggestions.push(option);
                }
            }
        }

        let needs_review = replacement.is_none();
        corrections.push(lint_correction(
            id,
            diagnostic,
            flagged,
            replacement.unwrap_or_default(),
            needs_review_message(diagnostic),
            suggestions,
            needs_review,
        ));
    }

    corrections.sort_by(|a, b| {
        a.orig_start
            .cmp(&b.orig_start)
            .then_with(|| a.orig_end.cmp(&b.orig_end))
            .then_with(|| a.id.cmp(&b.id))
    });
    style_advice.sort_by(|a, b| {
        a.orig_start
            .cmp(&b.orig_start)
            .then_with(|| a.id.cmp(&b.id))
    });
    (corrections, style_advice)
}

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let start = start.min(units.len());
    let end = end.clamp(start, units.len());
    String::from_utf16(&units[start..end]).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TokenKind {
    Word,
    Whitespace,
    Punctuation,
}

#[derive(Debug, Clone)]
struct Token<'a> {
    kind: TokenKind,
    start: usize,
    end: usize,
    text: &'a str,
    key: String,
}

/// Section 4 lookup table: how corrections are categorised and scored.
///
/// Keep category/severity policy in this one place. Diagnostic categories win
/// when a hunk overlaps a linter diagnostic; otherwise simple hunk heuristics
/// apply. Severity is Low/Medium by category, with High reserved for linter
/// errors and word-changing hunks in Comprehensive mode.
fn base_severity_for(category: Category) -> CorrectionSeverity {
    match category {
        Category::Spelling | Category::Grammar => CorrectionSeverity::Medium,
        Category::Punctuation | Category::Capitalisation | Category::Style => {
            CorrectionSeverity::Low
        }
    }
}

fn severity_for(
    category: Category,
    flagged_high: bool,
    level: CorrectionLevel,
    changes_word: bool,
) -> CorrectionSeverity {
    if flagged_high || (level == CorrectionLevel::Comprehensive && changes_word) {
        CorrectionSeverity::High
    } else {
        base_severity_for(category)
    }
}

fn normalize_char(ch: char) -> char {
    match ch {
        '’' | '‘' | '\'' => '\'',
        '“' | '”' | '"' => '"',
        '–' | '—' | '-' => '-',
        other => other,
    }
}

#[derive(Debug, Clone, Copy)]
struct TypographyStyle {
    curly_apostrophes: bool,
    curly_double_quotes: bool,
}

fn typography_style(text: &str) -> TypographyStyle {
    TypographyStyle {
        curly_apostrophes: text.contains('’') || text.contains('‘'),
        curly_double_quotes: text.contains('“') || text.contains('”'),
    }
}

fn is_opening_quote_context(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(ch) => {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '(' | '[' | '{' | '<' | '—' | '–' | '-' | '“' | '‘' | '"' | '\''
                )
        }
    }
}

/// Convert straight quotes/apostrophes in newly inserted text to curly ones
/// when the source document already uses curly typography. Equal tokens keep
/// their original glyphs (`changed_mask` marks which characters came from the
/// model rather than the original).
fn apply_curly_typography(text: &str, changed_mask: &[bool], style: TypographyStyle) -> String {
    if !style.curly_apostrophes && !style.curly_double_quotes {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, ch) in chars.iter().copied().enumerate() {
        let changed = changed_mask.get(index).copied().unwrap_or(true);
        if changed && ch == '\'' && style.curly_apostrophes {
            let prev = index.checked_sub(1).map(|i| chars[i]);
            let next = chars.get(index + 1).copied();
            let opening = is_opening_quote_context(prev)
                && next.is_some_and(|next| is_word_char(next) || next == '"' || next == '“');
            out.push(if opening { '‘' } else { '’' });
        } else if changed && ch == '"' && style.curly_double_quotes {
            let prev = index.checked_sub(1).map(|i| chars[i]);
            out.push(if is_opening_quote_context(prev) {
                '“'
            } else {
                '”'
            });
        } else {
            out.push(ch);
        }
    }
    out
}

fn normalize_whitespace_into(text: &str, out: &mut String) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
}

fn token_key(kind: TokenKind, text: &str) -> String {
    let mut key = String::with_capacity(text.len() + 2);
    key.push(match kind {
        TokenKind::Word => 'w',
        TokenKind::Whitespace => 's',
        TokenKind::Punctuation => 'p',
    });
    key.push(':');
    if kind == TokenKind::Whitespace {
        normalize_whitespace_into(text, &mut key);
    } else {
        for ch in text.chars() {
            key.push(normalize_char(ch));
        }
    }
    key
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || is_combining_mark(ch)
}

fn is_join_char(ch: char) -> bool {
    matches!(ch, '\'' | '’' | '‘' | '-' | '–' | '—')
}

fn tokenize(text: &str) -> Vec<Token<'_>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;

    while index < chars.len() {
        let start_index = index;
        let start = chars[index].0;
        let ch = chars[index].1;
        let kind;

        if ch.is_whitespace() {
            kind = TokenKind::Whitespace;
            index += 1;
            while index < chars.len() && chars[index].1.is_whitespace() {
                index += 1;
            }
        } else if is_word_char(ch) {
            kind = TokenKind::Word;
            index += 1;
            while index < chars.len() {
                let current = chars[index].1;
                if is_word_char(current) {
                    index += 1;
                    continue;
                }
                if is_join_char(current)
                    && index > start_index
                    && index + 1 < chars.len()
                    && is_word_char(chars[index - 1].1)
                    && is_word_char(chars[index + 1].1)
                {
                    index += 1;
                    continue;
                }
                break;
            }
        } else {
            kind = TokenKind::Punctuation;
            index += 1;
            while index < chars.len() {
                let current = chars[index].1;
                if current.is_whitespace() || is_word_char(current) {
                    break;
                }
                index += 1;
            }
        }

        let end = if index < chars.len() {
            chars[index].0
        } else {
            text.len()
        };
        let token_text = &text[start..end];
        tokens.push(Token {
            kind,
            start,
            end,
            text: token_text,
            key: token_key(kind, token_text),
        });
    }

    tokens
}

#[derive(Debug, Clone)]
struct RawHunk {
    old: Range<usize>,
    new: Range<usize>,
}

fn gap_is_only_whitespace(
    gap_old: &[Range<usize>],
    old_tokens: &[Token<'_>],
    gap_new: &[Range<usize>],
    new_tokens: &[Token<'_>],
) -> bool {
    gap_old.iter().all(|range| {
        old_tokens[range.clone()]
            .iter()
            .all(|t| t.kind == TokenKind::Whitespace)
    }) && gap_new.iter().all(|range| {
        new_tokens[range.clone()]
            .iter()
            .all(|t| t.kind == TokenKind::Whitespace)
    })
}

fn build_hunks(
    old_tokens: &[Token<'_>],
    new_tokens: &[Token<'_>],
    equal_new_to_old: &mut [Option<usize>],
    original: &str,
    diagnostics: &[Diagnostic],
) -> Vec<RawHunk> {
    let old_keys: Vec<&str> = old_tokens.iter().map(|token| token.key.as_str()).collect();
    let new_keys: Vec<&str> = new_tokens.iter().map(|token| token.key.as_str()).collect();
    let ops = capture_diff_slices(Algorithm::Myers, &old_keys, &new_keys);

    let mut hunks: Vec<RawHunk> = Vec::new();
    let mut gap_old: Vec<Range<usize>> = Vec::new();
    let mut gap_new: Vec<Range<usize>> = Vec::new();
    let mut seen_change = false;

    for op in ops {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for offset in 0..len {
                    equal_new_to_old[new_index + offset] = Some(old_index + offset);
                }
                if seen_change && len > 0 {
                    gap_old.push(old_index..old_index + len);
                    gap_new.push(new_index..new_index + len);
                }
            }
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => {
                push_or_merge_hunk(
                    &mut hunks,
                    RawHunk {
                        old: old_index..old_index + old_len,
                        new: new_index..new_index,
                    },
                    &gap_old,
                    &gap_new,
                    old_tokens,
                    new_tokens,
                    seen_change,
                    original,
                    diagnostics,
                );
                gap_old.clear();
                gap_new.clear();
                seen_change = true;
            }
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => {
                push_or_merge_hunk(
                    &mut hunks,
                    RawHunk {
                        old: old_index..old_index,
                        new: new_index..new_index + new_len,
                    },
                    &gap_old,
                    &gap_new,
                    old_tokens,
                    new_tokens,
                    seen_change,
                    original,
                    diagnostics,
                );
                gap_old.clear();
                gap_new.clear();
                seen_change = true;
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                push_or_merge_hunk(
                    &mut hunks,
                    RawHunk {
                        old: old_index..old_index + old_len,
                        new: new_index..new_index + new_len,
                    },
                    &gap_old,
                    &gap_new,
                    old_tokens,
                    new_tokens,
                    seen_change,
                    original,
                    diagnostics,
                );
                gap_old.clear();
                gap_new.clear();
                seen_change = true;
            }
        }
    }

    hunks
}

fn share_diagnostic(
    first: &Range<usize>,
    second: &Range<usize>,
    old_tokens: &[Token<'_>],
    original: &str,
    diagnostics: &[Diagnostic],
) -> bool {
    let (first_start, first_end) = old_span_bytes(old_tokens, first, original);
    let (first_start, first_end) = (
        byte_to_utf16(original, first_start),
        byte_to_utf16(original, first_end),
    );
    let (second_start, second_end) = old_span_bytes(old_tokens, second, original);
    let (second_start, second_end) = (
        byte_to_utf16(original, second_start),
        byte_to_utf16(original, second_end),
    );
    diagnostics.iter().any(|diagnostic| {
        overlaps(diagnostic, first_start, first_end)
            && overlaps(diagnostic, second_start, second_end)
    })
}

fn word_count_in_range(tokens: &[Token<'_>], range: &Range<usize>) -> usize {
    tokens[range.clone()]
        .iter()
        .filter(|token| token.kind == TokenKind::Word)
        .count()
}

#[allow(clippy::too_many_arguments)]
fn push_or_merge_hunk(
    hunks: &mut Vec<RawHunk>,
    raw: RawHunk,
    gap_old: &[Range<usize>],
    gap_new: &[Range<usize>],
    old_tokens: &[Token<'_>],
    new_tokens: &[Token<'_>],
    seen_change: bool,
    original: &str,
    diagnostics: &[Diagnostic],
) {
    if seen_change && let Some(last) = hunks.last_mut() {
        let contiguous = gap_old.is_empty() && gap_new.is_empty();
        let whitespace_gap = gap_is_only_whitespace(gap_old, old_tokens, gap_new, new_tokens);
        let combined_old = last.old.start..last.old.end.max(raw.old.end);
        let combined_new = last.new.start..last.new.end.max(raw.new.end);
        let one_sided_single_word = word_count_in_range(old_tokens, &combined_old) <= 1
            || word_count_in_range(new_tokens, &combined_new) <= 1;
        let one_diagnostic =
            share_diagnostic(&last.old, &raw.old, old_tokens, original, diagnostics);
        if contiguous || (whitespace_gap && (one_sided_single_word || one_diagnostic)) {
            last.old.end = combined_old.end;
            last.new.end = combined_new.end;
            return;
        }
    }
    hunks.push(raw);
}

fn old_span_bytes(tokens: &[Token<'_>], range: &Range<usize>, original: &str) -> (usize, usize) {
    let start = if range.start < tokens.len() {
        tokens[range.start].start
    } else {
        original.len()
    };
    if range.start == range.end {
        return (start, start);
    }
    let end = if range.end <= tokens.len() {
        tokens[range.end - 1].end
    } else {
        original.len()
    };
    (start, end)
}

fn overlaps(diagnostic: &Diagnostic, start: usize, end: usize) -> bool {
    if start == end {
        diagnostic.start <= start && start < diagnostic.end
    } else {
        diagnostic.start < end && start < diagnostic.end
    }
}

fn overlapping_diagnostics(
    start: usize,
    end: usize,
    diagnostics: &[Diagnostic],
) -> Vec<&Diagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| overlaps(diagnostic, start, end))
        .collect()
}

/// True when the correction is backed by a Harper spelling or grammar finding.
/// These changes must never be auto-rejected by the optional decision check.
pub fn backed_by_harper_spelling_or_grammar(
    correction: &Correction,
    diagnostics: &[Diagnostic],
) -> bool {
    diagnostics.iter().any(|diagnostic| {
        diagnostic.source == DiagnosticSource::Harper
            && matches!(diagnostic.category, Category::Spelling | Category::Grammar)
            && spans_overlap(
                correction.orig_start,
                correction.orig_end,
                diagnostic.start,
                diagnostic.end,
            )
    })
}

/// Largest edit distance (in characters) between two single-word forms that
/// the decision check treats as a typo fix rather than a wording change.
pub const MAX_TYPO_EDIT_DISTANCE: usize = 2;

fn normalized_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(normalize_char)
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn count_words(text: &str) -> usize {
    tokenize(text)
        .iter()
        .filter(|token| token.kind == TokenKind::Word)
        .count()
}

fn word_sequence(text: &str) -> Vec<Vec<char>> {
    let tokens = tokenize(text);
    tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Word)
        .map(|token| normalized_chars(token.text))
        .collect()
}

/// True when two slices contain the same words in the same order and differ
/// only in casing, punctuation, whitespace or typographic glyphs.
pub(crate) fn differs_only_in_case_punctuation_whitespace_or_typography(
    orig: &str,
    replacement: &str,
) -> bool {
    word_sequence(orig) == word_sequence(replacement)
}

fn non_whitespace_normalized_chars(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .map(normalize_char)
        .collect()
}

/// True when the two slices differ only in spacing or typographic glyphs
/// (quotes, apostrophes, dashes).
pub(crate) fn differs_only_in_whitespace_or_typography(orig: &str, replacement: &str) -> bool {
    non_whitespace_normalized_chars(orig) == non_whitespace_normalized_chars(replacement)
}

/// True when the change replaces one word with another using a small edit
/// distance, such as a typo fix.
pub(crate) fn is_single_word_typo_fix(orig: &str, replacement: &str) -> bool {
    let old_words: Vec<String> = tokenize(orig)
        .into_iter()
        .filter(|token| token.kind == TokenKind::Word)
        .map(|token| token.text.to_owned())
        .collect();
    let new_words: Vec<String> = tokenize(replacement)
        .into_iter()
        .filter(|token| token.kind == TokenKind::Word)
        .map(|token| token.text.to_owned())
        .collect();
    if old_words.len() != 1 || new_words.len() != 1 {
        return false;
    }
    let old = normalized_chars(&old_words[0]);
    let new = normalized_chars(&new_words[0]);
    edit_distance_chars(&old, &new) <= MAX_TYPO_EDIT_DISTANCE
}

fn contains_word(text: &str) -> bool {
    tokenize(text)
        .iter()
        .any(|token| token.kind == TokenKind::Word)
}

fn category_for_hunk(orig: &str, replacement: &str, overlap: &[&Diagnostic]) -> Category {
    // A spelling or grammar finding outranks a superficial capitalisation
    // match: `tiths -> This` is a spelling fix, not a capitalisation change.
    let substantive = best_diagnostic(
        overlap
            .iter()
            .copied()
            .filter(|diagnostic| {
                matches!(diagnostic.category, Category::Spelling | Category::Grammar)
            }),
    );
    if let Some(diagnostic) = substantive {
        return diagnostic.category;
    }
    if !orig.is_empty()
        && !replacement.is_empty()
        && orig != replacement
        && orig.to_lowercase() == replacement.to_lowercase()
    {
        return Category::Capitalisation;
    }
    if let Some(diagnostic) = best_diagnostic(overlap.iter().copied()) {
        return diagnostic.category;
    }
    if !contains_word(orig) && !contains_word(replacement) {
        return Category::Punctuation;
    }
    Category::Style
}

/// Compute corrections between `original` and `corrected`.
///
/// Offsets are UTF-16 code unit offsets in `original`.
pub fn diff_corrections(
    original: &str,
    corrected: &str,
    diagnostics: &[Diagnostic],
    level: CorrectionLevel,
) -> DiffResult {
    let old_tokens = tokenize(original);
    let new_tokens = tokenize(corrected);
    let mut equal_new_to_old = vec![None; new_tokens.len()];
    let hunks = build_hunks(
        &old_tokens,
        &new_tokens,
        &mut equal_new_to_old,
        original,
        diagnostics,
    );

    let mut corrections = Vec::with_capacity(hunks.len());
    let mut added_words = 0usize;
    let mut removed_words = 0usize;
    let style = typography_style(original);

    for (index, hunk) in hunks.into_iter().enumerate() {
        let (byte_start, byte_end) = old_span_bytes(&old_tokens, &hunk.old, original);
        let orig = original[byte_start..byte_end].to_owned();

        let mut replacement = String::new();
        let mut replacement_changed = Vec::new();
        for new_index in hunk.new.clone() {
            let token = &new_tokens[new_index];
            let (text, changed) = if let Some(old_index) = equal_new_to_old[new_index] {
                (old_tokens[old_index].text, false)
            } else {
                (token.text, true)
            };
            replacement.push_str(text);
            for _ in 0..text.chars().count() {
                replacement_changed.push(changed);
            }
        }
        let replacement = apply_curly_typography(&replacement, &replacement_changed, style);

        let orig_start = byte_to_utf16(original, byte_start);
        let orig_end = byte_to_utf16(original, byte_end);
        let overlap = overlapping_diagnostics(orig_start, orig_end, diagnostics);
        let category = category_for_hunk(&orig, &replacement, &overlap);
        let flagged_high = overlap
            .iter()
            .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error);
        let changes_word = contains_word(&orig) || contains_word(&replacement);
        let severity = severity_for(category, flagged_high, level, changes_word);

        added_words += count_words(&replacement);
        removed_words += count_words(&orig);

        corrections.push(Correction {
            id: format!("hunk-{}", index + 1),
            orig_start,
            orig_end,
            orig,
            replacement,
            category,
            severity,
            explanation: None,
            suggestions: Vec::new(),
            needs_review: false,
            optional: false,
            warnings: Vec::new(),
        });
    }

    DiffResult {
        corrections,
        added_words,
        removed_words,
    }
}

/// Rebuild the displayed output from the original text and the ordered hunk
/// list. Rejected hunks keep the original slice; pending and accepted hunks
/// use the replacement text (matching Kagi's default of showing the full
/// correction set). Offsets always refer to `original`.
pub fn resolve_output(
    original: &str,
    corrections: &[Correction],
    states: &[CorrectionState],
) -> String {
    let mut output = String::with_capacity(original.len());
    let mut cursor = 0usize;

    for (index, correction) in corrections.iter().enumerate() {
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        if start < cursor || end < start || end > original.len() {
            continue;
        }
        output.push_str(&original[cursor..start]);
        let state = states
            .get(index)
            .copied()
            .unwrap_or(CorrectionState::Pending);
        match state {
            CorrectionState::Rejected => output.push_str(&original[start..end]),
            CorrectionState::Pending | CorrectionState::Accepted
                if !correction.needs_review =>
            {
                output.push_str(&correction.replacement);
            }
            // Needs-review cards carry no replacement; accepting or leaving
            // them pending must never change the text.
            _ => output.push_str(&original[start..end]),
        }
        cursor = end;
    }

    output.push_str(&original[cursor..]);
    output
}

fn normalize_typography(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '’' | '‘' => '\'',
            '“' | '”' => '"',
            '–' | '—' => '-',
            other => other,
        })
        .collect()
}

/// Signature used to tell whether a diagnostic on the corrected text already
/// existed in the original. Harper messages include the flagged word, so a new
/// spelling finding produces a new message; Vale rules usually don't, so a
/// shifted span with the same message is recognised as the same finding.
fn verification_signature(diagnostic: &Diagnostic) -> (DiagnosticSource, Category, String) {
    (
        diagnostic.source,
        diagnostic.category,
        diagnostic.message.trim().to_owned(),
    )
}

/// Stage E (Best mode): re-lint the corrected text and attach warnings to the
/// correction whose replacement introduced each new diagnostic.
///
/// Diagnostics already present in the original are ignored, including when the
/// same finding occurred multiple times. A warning is only attached when the
/// new diagnostic overlaps the replacement span of a hunk in the corrected
/// text, so warnings stay tied to the change that caused them.
pub fn attach_verification_warnings(
    original: &str,
    corrected: &str,
    original_diagnostics: &[Diagnostic],
    corrected_diagnostics: &[Diagnostic],
    corrections: &mut [Correction],
) {
    if corrections.is_empty() || corrected_diagnostics.is_empty() {
        return;
    }

    // Rebuild the displayed output while recording each replacement's byte
    // range in the corrected text.
    let mut rebuilt = String::with_capacity(original.len());
    let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(corrections.len());
    let mut cursor = 0usize;
    for correction in corrections.iter() {
        let start = utf16_to_byte(original, correction.orig_start);
        let end = utf16_to_byte(original, correction.orig_end);
        if start < cursor || end < start || end > original.len() {
            return;
        }
        rebuilt.push_str(&original[cursor..start]);
        let rep_start = rebuilt.len();
        rebuilt.push_str(&correction.replacement);
        ranges.push((rep_start, rebuilt.len()));
        cursor = end;
    }
    rebuilt.push_str(&original[cursor..]);
    if normalize_typography(&rebuilt) != normalize_typography(corrected) {
        return;
    }
    let rebuilt_units: Vec<u16> = rebuilt.encode_utf16().collect();
    let mut original_counts: std::collections::HashMap<
        (DiagnosticSource, Category, String),
        usize,
    > = std::collections::HashMap::new();
    for diagnostic in original_diagnostics {
        *original_counts
            .entry(verification_signature(diagnostic))
            .or_insert(0) += 1;
    }

    for diagnostic in corrected_diagnostics {
        if diagnostic.start >= diagnostic.end {
            continue;
        }
        let signature = verification_signature(diagnostic);
        match original_counts.get_mut(&signature) {
            Some(count) if *count > 0 => {
                *count -= 1;
                continue;
            }
            _ => {}
        }
        let d_start = diagnostic.start.min(rebuilt_units.len());
        let d_end = diagnostic.end.clamp(d_start, rebuilt_units.len());
        for (correction, (rep_start, rep_end)) in corrections.iter_mut().zip(ranges.iter()) {
            let start = byte_to_utf16(&rebuilt, *rep_start);
            let end = byte_to_utf16(&rebuilt, *rep_end);
            if spans_overlap(start, end, d_start, d_end)
                && !correction.warnings.iter().any(|w| w == &diagnostic.message)
            {
                correction.warnings.push(diagnostic.message.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::{DiagnosticSource, DiagnosticSuggestion};
    use crate::presets::Preset;

    fn diagnostic(start: usize, end: usize, category: Category) -> Diagnostic {
        Diagnostic {
            source: DiagnosticSource::Harper,
            start,
            end,
            category,
            message: String::new(),
            suggestions: Vec::new(),
            severity: DiagnosticSeverity::Warning,
            rule: None,
        }
    }

    fn states(n: usize, state: CorrectionState) -> Vec<CorrectionState> {
        vec![state; n]
    }

    fn utf16_slice(text: &str, start: usize, end: usize) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[start..end]).unwrap()
    }

    fn assert_accept_all(name: &str, original: &str, corrected: &str, corrections: &[Correction]) {
        let accepted = resolve_output(
            original,
            corrections,
            &states(corrections.len(), CorrectionState::Accepted),
        );
        assert_eq!(
            normalize_typography(&accepted),
            normalize_typography(corrected),
            "{name}"
        );

        let original_bytes = original.as_bytes();
        let accepted_bytes = accepted.as_bytes();
        let mut orig_cursor = 0usize;
        let mut out_cursor = 0usize;
        for correction in corrections {
            let start = utf16_to_byte(original, correction.orig_start);
            let end = utf16_to_byte(original, correction.orig_end);
            assert!(
                orig_cursor <= start && start <= end,
                "{name}: {}",
                correction.id
            );
            let unchanged = &original_bytes[orig_cursor..start];
            assert_eq!(
                &accepted_bytes[out_cursor..out_cursor + unchanged.len()],
                unchanged,
                "{name}: unchanged region before {}",
                correction.id
            );
            out_cursor += unchanged.len() + correction.replacement.len();
            orig_cursor = end;
        }
        let remaining = &original_bytes[orig_cursor..];
        assert_eq!(
            &accepted_bytes[out_cursor..],
            remaining,
            "{name}: unchanged trailing region"
        );
    }

    fn expected_output(
        original: &str,
        corrections: &[Correction],
        states: &[CorrectionState],
    ) -> String {
        let units: Vec<u16> = original.encode_utf16().collect();
        let mut output: Vec<u16> = Vec::new();
        let mut cursor = 0usize;
        for (index, correction) in corrections.iter().enumerate() {
            assert!(correction.orig_start <= correction.orig_end);
            assert!(correction.orig_start >= cursor);
            output.extend_from_slice(&units[cursor..correction.orig_start]);
            let state = states
                .get(index)
                .copied()
                .unwrap_or(CorrectionState::Pending);
            match state {
                CorrectionState::Rejected => {
                    output.extend_from_slice(&units[correction.orig_start..correction.orig_end]);
                }
                CorrectionState::Pending | CorrectionState::Accepted => {
                    output.extend(correction.replacement.encode_utf16());
                }
            }
            cursor = correction.orig_end;
        }
        output.extend_from_slice(&units[cursor..]);
        String::from_utf16(&output).unwrap()
    }

    #[test]
    fn tokenizer_splits_words_whitespace_and_punctuation() {
        let tokens = tokenize("Hello,  world!\r\nIt’s — fine.");
        let kinds: Vec<TokenKind> = tokens.iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Word,
                TokenKind::Punctuation,
                TokenKind::Whitespace,
                TokenKind::Word,
                TokenKind::Punctuation,
                TokenKind::Whitespace,
                TokenKind::Word,
                TokenKind::Whitespace,
                TokenKind::Punctuation,
                TokenKind::Whitespace,
                TokenKind::Word,
                TokenKind::Punctuation,
            ]
        );
        assert_eq!(tokens[0].text, "Hello");
        assert_eq!(tokens[6].text, "It’s");
        assert_eq!(tokens[10].text, "fine");
    }

    #[test]
    fn typography_only_changes_are_ignored_and_keep_original_glyphs() {
        let original = "It’s “fine” — really, isn’t it?";
        let corrected = "It's \"fine\" - really, isn't it?";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        assert!(result.corrections.is_empty(), "{:?}", result.corrections);
        assert_eq!(resolve_output(original, &result.corrections, &[]), original);
    }

    #[test]
    fn line_ending_only_changes_are_ignored() {
        let original = "Line one\r\nLine two\rLine three\n";
        let corrected = "Line one\nLine two\nLine three\n";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        assert!(result.corrections.is_empty(), "{:?}", result.corrections);
        assert_eq!(resolve_output(original, &result.corrections, &[]), original);
    }

    #[test]
    fn typography_equal_tokens_keep_original_glyphs_around_a_real_change() {
        let original = "It’s teh “best” — really";
        let corrected = "It's the \"best\" - really";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
        assert_eq!(result.corrections.len(), 1, "{:?}", result.corrections);
        let correction = &result.corrections[0];
        assert_eq!(correction.orig, "teh");
        assert_eq!(correction.replacement, "the");
        assert_eq!(
            resolve_output(
                original,
                &result.corrections,
                &states(result.corrections.len(), CorrectionState::Accepted)
            ),
            "It’s the “best” — really"
        );
    }

    #[test]
    fn regression_typography_flattening_preserves_original_outside_real_change() {
        let original = "It’s “fine” — really, isn’t it? The edit’s here — done.";
        let corrected = "It's \"fine\" - really, isn't it? The edit is here - done.";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
        assert_eq!(result.corrections.len(), 1, "{:?}", result.corrections);
        let correction = &result.corrections[0];
        assert_eq!(correction.orig, "edit’s");
        assert_eq!(correction.replacement, "edit is");

        let rejected = resolve_output(
            original,
            &result.corrections,
            &states(result.corrections.len(), CorrectionState::Rejected),
        );
        assert_eq!(rejected.as_bytes(), original.as_bytes());

        let accepted = resolve_output(
            original,
            &result.corrections,
            &states(result.corrections.len(), CorrectionState::Accepted),
        );
        assert_eq!(
            accepted,
            "It’s “fine” — really, isn’t it? The edit is here — done."
        );
    }

    #[test]
    fn inserted_straight_quotes_follow_curly_document_typography() {
        let original = "It’s “okay”: teh.";
        let corrected = "It's \"okay\": \"the\".";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
        assert_eq!(result.corrections.len(), 1, "{:?}", result.corrections);
        let correction = &result.corrections[0];
        assert_eq!(correction.orig, "teh.");
        assert_eq!(correction.replacement, "“the”.");
        let accepted = resolve_output(
            original,
            &result.corrections,
            &states(result.corrections.len(), CorrectionState::Accepted),
        );
        assert_eq!(accepted, "It’s “okay”: “the”.");
    }

    #[test]
    fn corrections_have_utf16_offsets_in_the_original() {
        let original = "😀 I’d even now not be considered a person — really.";
        let corrected = "😀 I wouldn’t even now be considered a person - really.";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
        assert!(!result.corrections.is_empty());
        for correction in &result.corrections {
            assert_eq!(
                utf16_slice(original, correction.orig_start, correction.orig_end),
                correction.orig
            );
        }
        assert_eq!(
            resolve_output(
                original,
                &result.corrections,
                &states(result.corrections.len(), CorrectionState::Accepted)
            ),
            "😀 I wouldn’t even now be considered a person — really."
        );
    }

    #[test]
    fn whitespace_separated_word_changes_stay_separate() {
        let result = diff_corrections(
            "laptpop anyways",
            "laptop anyway",
            &[],
            CorrectionLevel::Standard,
        );
        assert_eq!(result.corrections.len(), 2, "{:?}", result.corrections);
        assert_eq!(result.corrections[0].orig, "laptpop");
        assert_eq!(result.corrections[0].replacement, "laptop");
        assert_eq!(
            (
                result.corrections[0].orig_start,
                result.corrections[0].orig_end
            ),
            (0, 7)
        );
        assert_eq!(result.corrections[1].orig, "anyways");
        assert_eq!(result.corrections[1].replacement, "anyway");
        assert_eq!(
            (
                result.corrections[1].orig_start,
                result.corrections[1].orig_end
            ),
            (8, 15)
        );
        assert_eq!(result.added_words, 2);
        assert_eq!(result.removed_words, 2);
    }

    #[test]
    fn multi_word_change_merges_when_one_diagnostic_spans_it() {
        let diagnostics = vec![diagnostic(0, 9, Category::Spelling)];
        let result = diff_corrections(
            "ryzen asi",
            "Ryzen AI",
            &diagnostics,
            CorrectionLevel::Standard,
        );
        assert_eq!(result.corrections.len(), 1, "{:?}", result.corrections);
        let correction = &result.corrections[0];
        assert_eq!(correction.orig, "ryzen asi");
        assert_eq!(correction.replacement, "Ryzen AI");
        assert_eq!((correction.orig_start, correction.orig_end), (0, 9));
        assert_eq!(correction.category, Category::Spelling);

        let split = diff_corrections("ryzen asi", "Ryzen AI", &[], CorrectionLevel::Standard);
        assert_eq!(split.corrections.len(), 2, "{:?}", split.corrections);
        assert_eq!(split.corrections[0].orig, "ryzen");
        assert_eq!(split.corrections[0].replacement, "Ryzen");
        assert_eq!(split.corrections[1].orig, "asi");
        assert_eq!(split.corrections[1].replacement, "AI");

        let separate_diagnostics = vec![
            diagnostic(0, 5, Category::Spelling),
            diagnostic(6, 9, Category::Spelling),
        ];
        let separate = diff_corrections(
            "ryzen asi",
            "Ryzen AI",
            &separate_diagnostics,
            CorrectionLevel::Standard,
        );
        assert_eq!(separate.corrections.len(), 2, "{:?}", separate.corrections);
    }

    #[test]
    fn hunks_separated_by_an_unchanged_word_stay_separate() {
        let original = "one two three";
        let corrected = "uno two tres";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        assert_eq!(result.corrections.len(), 2, "{:?}", result.corrections);
        assert_eq!(result.corrections[0].orig, "one");
        assert_eq!(result.corrections[0].replacement, "uno");
        assert_eq!(result.corrections[1].orig, "three");
        assert_eq!(result.corrections[1].replacement, "tres");
        assert_eq!(result.corrections[0].orig_end, 3);
        assert_eq!(result.corrections[1].orig_start, 8);
    }

    #[test]
    fn insertions_and_deletions_roundtrip() {
        let original = "Hello brave world.";
        let corrected = "Hello world.";
        let deletion = diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        assert_eq!(
            resolve_output(
                original,
                &deletion.corrections,
                &states(deletion.corrections.len(), CorrectionState::Accepted)
            ),
            corrected
        );
        assert!(!deletion.corrections.is_empty());
        assert!(
            deletion
                .corrections
                .iter()
                .all(|c| c.replacement.is_empty())
        );

        let insertion = diff_corrections(corrected, original, &[], CorrectionLevel::Standard);
        assert_eq!(
            resolve_output(
                corrected,
                &insertion.corrections,
                &states(insertion.corrections.len(), CorrectionState::Accepted)
            ),
            original
        );
        assert!(insertion.corrections.iter().all(|c| c.orig.is_empty()));
        for correction in &insertion.corrections {
            assert_eq!(correction.orig_start, correction.orig_end);
        }
    }

    #[test]
    fn categories_and_severities_follow_the_stage_c_table() {
        let original = "This is teh best, really";
        let corrected = "This is the best; really";
        let diagnostics = vec![diagnostic(8, 11, Category::Spelling)];
        let result = diff_corrections(original, corrected, &diagnostics, CorrectionLevel::Standard);
        assert_eq!(result.corrections.len(), 2, "{:?}", result.corrections);
        assert_eq!(result.corrections[0].category, Category::Spelling);
        assert_eq!(result.corrections[0].severity, CorrectionSeverity::Medium);
        assert_eq!(result.corrections[1].category, Category::Punctuation);
        assert_eq!(result.corrections[1].severity, CorrectionSeverity::Low);

        let capitalization =
            diff_corrections("hello world", "Hello world", &[], CorrectionLevel::Standard);
        assert_eq!(capitalization.corrections.len(), 1);
        assert_eq!(
            capitalization.corrections[0].category,
            Category::Capitalisation
        );
        assert_eq!(
            capitalization.corrections[0].severity,
            CorrectionSeverity::Low
        );

        let capitalised_overlap = diff_corrections(
            "hello world",
            "Hello world",
            &[diagnostic(0, 5, Category::Punctuation)],
            CorrectionLevel::Standard,
        );
        assert_eq!(capitalised_overlap.corrections.len(), 1);
        assert_eq!(
            capitalised_overlap.corrections[0].category,
            Category::Capitalisation
        );

        let style = diff_corrections(
            "This is very good",
            "This is good",
            &[],
            CorrectionLevel::Standard,
        );
        assert_eq!(style.corrections.len(), 1);
        assert_eq!(style.corrections[0].category, Category::Style);
        assert_eq!(style.corrections[0].severity, CorrectionSeverity::Low);

        let mut flagged = diagnostic(0, 4, Category::Style);
        flagged.severity = DiagnosticSeverity::Error;
        let high = diff_corrections("Good text", "Bad text", &[flagged], CorrectionLevel::Light);
        assert_eq!(high.corrections[0].category, Category::Style);
        assert_eq!(high.corrections[0].severity, CorrectionSeverity::High);

        let comprehensive = diff_corrections(
            "This is good",
            "This is fine",
            &[],
            CorrectionLevel::Comprehensive,
        );
        assert_eq!(
            comprehensive.corrections[0].severity,
            CorrectionSeverity::High
        );

        let comprehensive_punct = diff_corrections(
            "This is good,",
            "This is good;",
            &[],
            CorrectionLevel::Comprehensive,
        );
        assert_eq!(comprehensive_punct.corrections.len(), 1);
        assert_eq!(
            comprehensive_punct.corrections[0].category,
            Category::Punctuation
        );
        assert_eq!(
            comprehensive_punct.corrections[0].severity,
            CorrectionSeverity::Low
        );
    }

    const FIXTURES: &[(&str, &str, &str)] = &[
        (
            "sample1",
            include_str!("../../samples/sample1.txt"),
            include_str!("../../samples/sample1.out.txt"),
        ),
        (
            "sample2",
            include_str!("../../samples/sample2.txt"),
            include_str!("../../samples/sample2.out.txt"),
        ),
        (
            "sample3",
            include_str!("../../samples/sample3.txt"),
            include_str!("../../samples/sample3.out.txt"),
        ),
    ];

    #[test]
    fn fixture_corrections_have_original_offsets_and_reject_cleanly() {
        for (name, original, corrected) in FIXTURES {
            let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
            assert!(
                !result.corrections.is_empty(),
                "{name} should have corrections"
            );
            for correction in &result.corrections {
                assert_eq!(
                    utf16_slice(original, correction.orig_start, correction.orig_end),
                    correction.orig,
                    "{name} hunk {}",
                    correction.id
                );
            }
            assert_accept_all(name, original, corrected, &result.corrections);
            let rejected = resolve_output(
                original,
                &result.corrections,
                &states(result.corrections.len(), CorrectionState::Rejected),
            );
            assert_eq!(rejected.as_bytes(), original.as_bytes(), "{name}");
        }
    }

    #[test]
    fn fixture_sample3_matches_the_acceptance_examples() {
        let (_, original, corrected) = FIXTURES[2];
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
        assert!(
            result
                .corrections
                .iter()
                .any(|c| c.orig.trim() == "I’d" && c.replacement.trim() == "I wouldn’t"),
            "{:?}",
            result.corrections
        );
        assert!(
            result
                .corrections
                .iter()
                .any(|c| c.orig.trim() == "not" && c.replacement.trim().is_empty()),
            "{:?}",
            result.corrections
        );
        assert!(
            result
                .corrections
                .iter()
                .any(|c| c.replacement.contains(',') && c.orig.is_empty()),
            "{:?}",
            result.corrections
        );
        assert!(
            result
                .corrections
                .iter()
                .any(|c| c.orig == "," && c.replacement == ";"),
            "{:?}",
            result.corrections
        );
        assert_accept_all("sample3", original, corrected, &result.corrections);
    }

    const EXHAUSTIVE_HUNK_LIMIT: usize = 12;
    const RANDOM_SAMPLE_COUNT: usize = 4096;
    const RANDOM_SAMPLE_SEED: u64 = 0x5EED_1234_ABCD_EF01;

    /// SplitMix64: a tiny deterministic PRNG for fixed-seed state sampling.
    fn next_random(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn random_states(count: usize, rng: &mut u64) -> Vec<CorrectionState> {
        (0..count)
            .map(|_| match next_random(rng) % 3 {
                0 => CorrectionState::Pending,
                1 => CorrectionState::Accepted,
                _ => CorrectionState::Rejected,
            })
            .collect()
    }

    fn assert_state_output(
        name: &str,
        original: &str,
        corrections: &[Correction],
        states_vec: &[CorrectionState],
    ) {
        let output = resolve_output(original, corrections, states_vec);
        assert_eq!(
            output,
            expected_output(original, corrections, states_vec),
            "{name}: states {states_vec:?}"
        );
        assert!(
            std::str::from_utf8(output.as_bytes()).is_ok(),
            "{name}: output must be valid UTF-8"
        );
    }

    #[test]
    fn property_every_state_combination_is_valid_text() {
        for (name, original, corrected) in FIXTURES {
            let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
            let count = result.corrections.len();
            if count <= EXHAUSTIVE_HUNK_LIMIT {
                let combinations = 3usize.pow(count as u32);
                for mut code in 0..combinations {
                    let mut states_vec = Vec::with_capacity(count);
                    for _ in 0..count {
                        let state = match code % 3 {
                            0 => CorrectionState::Pending,
                            1 => CorrectionState::Accepted,
                            _ => CorrectionState::Rejected,
                        };
                        states_vec.push(state);
                        code /= 3;
                    }
                    assert_state_output(name, original, &result.corrections, &states_vec);
                }
            } else {
                assert_state_output(
                    name,
                    original,
                    &result.corrections,
                    &states(count, CorrectionState::Accepted),
                );
                assert_state_output(
                    name,
                    original,
                    &result.corrections,
                    &states(count, CorrectionState::Rejected),
                );
                let mut rng = RANDOM_SAMPLE_SEED;
                for _ in 0..RANDOM_SAMPLE_COUNT {
                    let states_vec = random_states(count, &mut rng);
                    assert_state_output(name, original, &result.corrections, &states_vec);
                }
            }
        }

        let original = "a b c d e";
        let corrected = "x y c z e";
        let result = diff_corrections(original, corrected, &[], CorrectionLevel::Standard);
        let count = result.corrections.len();
        let combinations = 3usize.pow(count as u32);
        for code in 0..combinations {
            let mut states_vec = Vec::with_capacity(count);
            let mut remaining = code;
            for _ in 0..count {
                states_vec.push(match remaining % 3 {
                    0 => CorrectionState::Pending,
                    1 => CorrectionState::Accepted,
                    _ => CorrectionState::Rejected,
                });
                remaining /= 3;
            }
            let output = resolve_output(original, &result.corrections, &states_vec);
            assert_eq!(
                output,
                expected_output(original, &result.corrections, &states_vec)
            );
            assert!(std::str::from_utf8(output.as_bytes()).is_ok());
        }
    }

    #[test]
    fn property_all_rejected_equals_original_byte_for_byte() {
        for (name, original, corrected) in FIXTURES {
            let result = diff_corrections(original, corrected, &[], CorrectionLevel::Light);
            assert_accept_all(name, original, corrected, &result.corrections);
            let rejected = resolve_output(
                original,
                &result.corrections,
                &states(result.corrections.len(), CorrectionState::Rejected),
            );
            assert_eq!(rejected.as_bytes(), original.as_bytes(), "{name}");
        }
    }

    #[test]
    fn pending_is_the_default_state() {
        let result = diff_corrections("teh cat", "the cat", &[], CorrectionLevel::Standard);
        assert_eq!(result.corrections.len(), 1);
        let pending = resolve_output("teh cat", &result.corrections, &[]);
        let accepted = resolve_output(
            "teh cat",
            &result.corrections,
            &states(result.corrections.len(), CorrectionState::Accepted),
        );
        assert_eq!(pending, accepted);
        assert_eq!(pending, "the cat");
    }

    #[test]
    fn default_preset_level_is_used_for_fixture_counts() {
        let preset = Preset::default();
        let (_, original, corrected) = FIXTURES[2];
        let result = diff_corrections(original, corrected, &[], preset.correction_level);
        assert_eq!(result.corrections.len(), 4, "{:?}", result.corrections);
        assert_eq!(result.added_words, 2);
        assert_eq!(result.removed_words, 2);
    }

    #[test]
    fn correction_levels_behave_on_the_fixtures() {
        for (name, original, corrected) in FIXTURES {
            for level in [
                CorrectionLevel::Light,
                CorrectionLevel::Standard,
                CorrectionLevel::Comprehensive,
            ] {
                let result = diff_corrections(original, corrected, &[], level);
                assert_accept_all(name, original, corrected, &result.corrections);
                let rejected = resolve_output(
                    original,
                    &result.corrections,
                    &states(result.corrections.len(), CorrectionState::Rejected),
                );
                assert_eq!(rejected.as_bytes(), original.as_bytes(), "{name} {level:?}");
                if level != CorrectionLevel::Comprehensive {
                    assert!(
                        result
                            .corrections
                            .iter()
                            .all(|c| c.severity != CorrectionSeverity::High),
                        "{name} {level:?}: {:?}",
                        result.corrections
                    );
                }
            }
        }

        let (_, original, corrected) = FIXTURES[2];
        let comprehensive =
            diff_corrections(original, corrected, &[], CorrectionLevel::Comprehensive);
        assert!(
            comprehensive
                .corrections
                .iter()
                .any(|c| c.severity == CorrectionSeverity::High),
            "{:?}",
            comprehensive.corrections
        );
    }

    fn lint_diagnostic(
        source: DiagnosticSource,
        start: usize,
        end: usize,
        category: Category,
        message: &str,
        severity: DiagnosticSeverity,
        suggestions: &[(&str, &str)],
    ) -> Diagnostic {
        Diagnostic {
            source,
            start,
            end,
            category,
            message: message.to_owned(),
            suggestions: suggestions
                .iter()
                .map(|(label, replacement)| DiagnosticSuggestion {
                    label: (*label).to_owned(),
                    replacement: (*replacement).to_owned(),
                })
                .collect(),
            severity,
            rule: None,
        }
    }

    /// A typo-filled paragraph with deterministic diagnostics: a Harper typo,
    /// a Harper capitalisation fix, a Vale grammar fix, a Vale style suggestion
    /// and an unsuggested Vale diagnostic.
    const TYPO_PARAGRAPH: &str =
        "This paragraph has several typos and a misspelled word that need review.";

    fn typo_diagnostics() -> Vec<Diagnostic> {
        // "paragraph has several typos" — Harper flags the misspelling.
        let typo_start = TYPO_PARAGRAPH.find("typo").unwrap();
        let mut diagnostics = vec![lint_diagnostic(
            DiagnosticSource::Harper,
            typo_start,
            typo_start + 4,
            Category::Spelling,
            "Did you mean \"typos\"?",
            DiagnosticSeverity::Warning,
            &[("typos", "typos")],
        )];
        // "capitalisation" — Vale flags and offers a fix.
        let capitalisation = lint_diagnostic(
            DiagnosticSource::Vale,
            17,
            24,
            Category::Punctuation,
            "Capitalize the heading.",
            DiagnosticSeverity::Error,
            &[("Capitalisation", "Capitalisation")],
        );
        diagnostics.push(capitalisation);
        // A Vale style suggestion and an unsuggested diagnostic.
        diagnostics.push(lint_diagnostic(
            DiagnosticSource::Vale,
            25,
            30,
            Category::Style,
            "Weak word.",
            DiagnosticSeverity::Suggestion,
            &[("replace", "substitute")],
        ));
        diagnostics.push(lint_diagnostic(
            DiagnosticSource::Vale,
            31,
            36,
            Category::Grammar,
            "Review this phrase.",
            DiagnosticSeverity::Warning,
            &[],
        ));
        diagnostics.sort_by_key(|diagnostic| (diagnostic.start, diagnostic.end));
        diagnostics
    }

    fn as_correction(correction: LintCorrection) -> Correction {
        Correction {
            id: correction.id,
            orig_start: correction.orig_start,
            orig_end: correction.orig_end,
            orig: correction.orig,
            replacement: correction.replacement,
            category: correction.category,
            severity: correction.severity,
            explanation: Some(correction.explanation),
            suggestions: correction.suggestions,
            needs_review: correction.needs_review,
            optional: false,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn build_lint_corrections_auto_applies_and_lists_everything() {
        let (corrections, style_advice) = build_lint_corrections(TYPO_PARAGRAPH, &typo_diagnostics());
        assert_eq!(corrections.len(), 3, "{corrections:?}");
        assert_eq!(style_advice.len(), 1, "{style_advice:?}");
        // Auto-applied: the Harper typo fix (spelling) and Vale capitalisation
        // fix; both carry their top suggestion.
        let applyable: Vec<_> = corrections
            .iter()
            .filter(|c| !c.needs_review)
            .collect();
        assert_eq!(applyable.len(), 2, "{corrections:?}");
        assert!(applyable.iter().all(|c| !c.suggestions.is_empty()));
        assert!(applyable.iter().all(|c| c.replacement == c.suggestions[0].replacement));
        // Listed as needs review: the unsuggested Vale diagnostic.
        let review: Vec<_> = corrections.iter().filter(|c| c.needs_review).collect();
        assert_eq!(review.len(), 1, "{corrections:?}");
        assert_eq!(review[0].replacement, "");
        // Style advice is returned separately and never auto-applied.
        assert_eq!(style_advice[0].category, Category::Style);
        assert!(style_advice[0].needs_review);
        assert_eq!(style_advice[0].replacement, "");
        // Disjoint spans in document order.
        for pair in corrections.windows(2) {
            assert!(pair[0].orig_end <= pair[1].orig_start, "{corrections:?}");
        }
        for correction in corrections.iter().chain(style_advice.iter()) {
            assert!(correction.orig_start <= correction.orig_end);
        }
    }

    #[test]
    fn build_lint_corrections_harper_wins_overlapping_fixes() {
        // Two diagnostics on the same span: Harper first, Vale second.
        let diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                4,
                Category::Spelling,
                "Spelling.",
                DiagnosticSeverity::Warning,
                &[("word", "word")],
            ),
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                4,
                Category::Grammar,
                "Grammar.",
                DiagnosticSeverity::Warning,
                &[("phrase", "phrase")],
            ),
        ];
        let (corrections, style_advice) = build_lint_corrections("word more", &diagnostics);
        assert_eq!(corrections.len(), 1, "{corrections:?}");
        assert_eq!(corrections[0].replacement, "word");
        assert!(style_advice.is_empty());
    }

    #[test]
    fn build_lint_corrections_harper_wins_even_when_vale_starts_first() {
        // Vale's span starts earlier and arrives first, but Harper overlaps it.
        let diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                5,
                Category::Grammar,
                "Grammar.",
                DiagnosticSeverity::Warning,
                &[("VALE", "VALE")],
            ),
            lint_diagnostic(
                DiagnosticSource::Harper,
                3,
                7,
                Category::Grammar,
                "Grammar.",
                DiagnosticSeverity::Warning,
                &[("HARPER", "HARPER")],
            ),
        ];
        let (corrections, _) = build_lint_corrections("word more", &diagnostics);
        assert_eq!(corrections.len(), 1, "{corrections:?}");
        assert_eq!(corrections[0].replacement, "HARPER");
        assert_eq!((corrections[0].orig_start, corrections[0].orig_end), (3, 7));
    }

    #[test]
    fn build_lint_corrections_style_does_not_block_fixes() {
        // A wide style span overlaps a concrete fix from the same linter and
        // starts earlier, but style advice must not suppress the fix.
        let diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                8,
                Category::Style,
                "Wordy.",
                DiagnosticSeverity::Suggestion,
                &[("shorten", "short")],
            ),
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                3,
                Category::Grammar,
                "Grammar.",
                DiagnosticSeverity::Warning,
                &[("THE", "THE")],
            ),
        ];
        let (corrections, style_advice) = build_lint_corrections("teh word", &diagnostics);
        assert_eq!(corrections.len(), 1, "{corrections:?}");
        assert_eq!(corrections[0].replacement, "THE");
        assert_eq!(style_advice.len(), 1);
        assert_eq!(style_advice[0].category, Category::Style);
    }

    #[test]
    fn overlapping_capitalisation_and_spelling_are_categorised_as_spelling() {
        let original = "tiths is a typo-ridden sentcince.";
        let corrected = "This is a typo-ridden sentence.";
        let diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                5,
                Category::Capitalisation,
                "This sentence does not start with a capital letter",
                DiagnosticSeverity::Suggestion,
                &[("Tiths", "Tiths")],
            ),
            lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                5,
                Category::Spelling,
                "Not a recognised word",
                DiagnosticSeverity::Warning,
                &[("This", "This")],
            ),
            lint_diagnostic(
                DiagnosticSource::Harper,
                20,
                29,
                Category::Spelling,
                "Did you mean sentence?",
                DiagnosticSeverity::Warning,
                &[("sentence", "sentence")],
            ),
        ];
        let result = diff_corrections(original, corrected, &diagnostics, CorrectionLevel::Light);
        let first = result
            .corrections
            .iter()
            .find(|correction| correction.orig == "tiths")
            .expect("expected a hunk for 'tiths'");
        assert_eq!(first.replacement, "This");
        assert_eq!(first.category, Category::Spelling);
        assert_eq!(first.severity, CorrectionSeverity::Medium);
        assert_accept_all("first-word-spelling", original, corrected, &result.corrections);
    }

    #[test]
    fn basic_mode_does_not_auto_apply_a_bare_capitalisation_of_a_non_word() {
        let original = "tiths is a typo-ridden sentcince with many errors. Also, did you know tht i have a laptop with a ryzen ai 9 hx 370 chip. it's decently cpool, and thats how this rproofreading software is working!!!!!! Wowee, what'a thing.";
        let diagnostics = crate::lint::harper::lint(original, crate::presets::Language::EnGb);
        let (lint_corrections, _) = build_lint_corrections(original, &diagnostics);
        let tiths = lint_corrections
            .iter()
            .find(|correction| correction.orig == "tiths")
            .expect("expected a Basic-mode card for 'tiths'");
        assert_eq!(tiths.category, Category::Spelling);
        assert!(tiths.needs_review, "{tiths:?}");
        assert_eq!(tiths.replacement, "", "must not auto-apply 'Tiths'");

        let corrections: Vec<Correction> = lint_corrections
            .into_iter()
            .map(as_correction)
            .collect();
        let rejected = resolve_output(
            original,
            &corrections,
            &states(corrections.len(), CorrectionState::Rejected),
        );
        assert_eq!(rejected.as_bytes(), original.as_bytes());
    }

    #[test]
    fn overlapping_lint_cards_merge_suggestions_and_keep_substantive_category() {
        let original = "tiths is a sentence.";
        let diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                5,
                Category::Capitalisation,
                "Start with a capital letter",
                DiagnosticSeverity::Suggestion,
                &[("Tiths", "Tiths")],
            ),
            lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                5,
                Category::Spelling,
                "Not a recognised word",
                DiagnosticSeverity::Warning,
                &[("This", "This"), ("These", "These")],
            ),
        ];
        let (corrections, _) = build_lint_corrections(original, &diagnostics);
        assert_eq!(corrections.len(), 1, "{corrections:?}");
        assert_eq!(corrections[0].category, Category::Spelling);
        assert_eq!(corrections[0].replacement, "");
        assert!(corrections[0].needs_review);
        assert_eq!(
            corrections[0]
                .suggestions
                .iter()
                .map(|option| option.replacement.as_str())
                .collect::<Vec<_>>(),
            vec!["This", "These"],
            "bare capitalisation of a misspelled word is never offered"
        );
    }

    #[test]
    fn verification_warns_only_on_new_diagnostics_and_attaches_to_the_causing_hunk() {
        let original = "The colour is grey and teh sky is blue.";
        let corrected = "The color is grey and the sky is blue.";
        let original_diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Harper,
                19,
                22,
                Category::Spelling,
                "Did you mean `the`?",
                DiagnosticSeverity::Warning,
                &[("the", "the")],
            ),
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                39,
                Category::Style,
                "Prefer plain language.",
                DiagnosticSeverity::Suggestion,
                &[],
            ),
        ];
        let mut result = diff_corrections(
            original,
            corrected,
            &original_diagnostics,
            CorrectionLevel::Light,
        );
        // Harness check: both corrections are for the two changed words.
        assert_eq!(result.corrections.len(), 2, "{:?}", result.corrections);
        let color_byte = corrected.find("color").unwrap();
        let corrected_diagnostics = vec![
            lint_diagnostic(
                DiagnosticSource::Harper,
                byte_to_utf16(corrected, color_byte),
                byte_to_utf16(corrected, color_byte + 5),
                Category::Spelling,
                "Did you mean `colour`?",
                DiagnosticSeverity::Warning,
                &[("colour", "colour")],
            ),
            lint_diagnostic(
                DiagnosticSource::Vale,
                0,
                39,
                Category::Style,
                "Prefer plain language.",
                DiagnosticSeverity::Suggestion,
                &[],
            ),
        ];
        attach_verification_warnings(
            original,
            corrected,
            &original_diagnostics,
            &corrected_diagnostics,
            &mut result.corrections,
        );
        let color = result
            .corrections
            .iter()
            .find(|c| c.replacement == "color")
            .unwrap();
        assert_eq!(color.warnings, vec!["Did you mean `colour`?"]);
        let the = result
            .corrections
            .iter()
            .find(|c| c.replacement == "the")
            .unwrap();
        assert!(the.warnings.is_empty(), "{:?}", the.warnings);
    }

    #[test]
    fn verification_ignores_repeated_existing_diagnostics_and_handles_typography() {
        let original = "It’s teh best.";
        let corrected = "It's the best.";
        let original_diagnostics = vec![lint_diagnostic(
            DiagnosticSource::Harper,
            5,
            8,
            Category::Spelling,
            "Did you mean `the`?",
            DiagnosticSeverity::Warning,
            &[("the", "the")],
        )];
        let corrected_diagnostics = vec![lint_diagnostic(
            DiagnosticSource::Harper,
            5,
            8,
            Category::Spelling,
            "Did you mean `the`?",
            DiagnosticSeverity::Warning,
            &[("the", "the")],
        )];
        let mut result = diff_corrections(
            original,
            corrected,
            &original_diagnostics,
            CorrectionLevel::Light,
        );
        attach_verification_warnings(
            original,
            corrected,
            &original_diagnostics,
            &corrected_diagnostics,
            &mut result.corrections,
        );
        assert!(
            result.corrections.iter().all(|c| c.warnings.is_empty()),
            "{:?}",
            result.corrections
        );
    }

    #[test]
    fn build_lint_corrections_doubtful_spelling_is_listed_not_applied() {
        // A spelling suggestion far from the flagged word (edit distance > 3).
        let diagnostics = vec![lint_diagnostic(
            DiagnosticSource::Harper,
            0,
            4,
            Category::Spelling,
            "Spelling.",
            DiagnosticSeverity::Warning,
            &[("completely-different-word", "completely-different-word")],
        )];
        let (corrections, style_advice) = build_lint_corrections("word more", &diagnostics);
        assert!(style_advice.is_empty());
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].needs_review);
        assert_eq!(corrections[0].replacement, "");
        // Its suggestions are still offered so the card can pick one.
        assert_eq!(
            corrections[0].suggestions[0].replacement,
            "completely-different-word"
        );
    }

    #[test]
    fn all_rejected_lint_corrections_equal_the_original() {
        let (lint_corrections, _) = build_lint_corrections(TYPO_PARAGRAPH, &typo_diagnostics());
        let corrections: Vec<Correction> = lint_corrections
            .into_iter()
            .map(as_correction)
            .collect();
        let rejected = resolve_output(
            TYPO_PARAGRAPH,
            &corrections,
            &states(corrections.len(), CorrectionState::Rejected),
        );
        assert_eq!(rejected.as_bytes(), TYPO_PARAGRAPH.as_bytes());
    }

    #[test]
    fn needs_review_corrections_keep_original_text_in_every_state() {
        let (lint_corrections, _) = build_lint_corrections(
            "teh word",
            &[lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                3,
                Category::Spelling,
                "Spelling.",
                DiagnosticSeverity::Warning,
                &[],
            )],
        );
        let corrections: Vec<Correction> = lint_corrections
            .into_iter()
            .map(as_correction)
            .collect();
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].needs_review);
        for state in [CorrectionState::Pending, CorrectionState::Accepted] {
            let output = resolve_output("teh word", &corrections, &[state]);
            assert_eq!(output.as_bytes(), b"teh word", "{state:?}");
        }
    }

    #[test]
    fn needs_review_cards_keep_no_suggestions_and_show_the_message() {
        let (corrections, style_advice) = build_lint_corrections(
            "teh word",
            &[lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                3,
                Category::Spelling,
                "Spelling.",
                DiagnosticSeverity::Warning,
                &[],
            )],
        );
        assert!(style_advice.is_empty());
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].needs_review);
        assert_eq!(corrections[0].orig, "teh");
        assert_eq!(corrections[0].explanation, "Spelling.");
        assert!(corrections[0].suggestions.is_empty());
    }

    #[test]
    fn empty_message_falls_back_to_needs_review_text() {
        // Style diagnostics go to `style_advice`; an empty message falls back
        // to the needs-review text there.
        let (corrections, style_advice) = build_lint_corrections(
            "teh word",
            &[lint_diagnostic(
                DiagnosticSource::Harper,
                0,
                3,
                Category::Style,
                "",
                DiagnosticSeverity::Suggestion,
                &[("the", "the")],
            )],
        );
        assert!(corrections.is_empty());
        assert_eq!(style_advice.len(), 1);
        assert_eq!(
            style_advice[0].explanation,
            "The linter flagged this; no suggestion was offered."
        );
    }

    #[test]
    fn decision_helpers_detect_whitespace_typography_and_small_typo_fixes() {
        assert!(differs_only_in_whitespace_or_typography(
            "  \"Hello\"",
            " “Hello” "
        ));
        assert!(differs_only_in_whitespace_or_typography("can not", "cannot"));
        assert!(differs_only_in_whitespace_or_typography("word—word", "word-word"));
        assert!(!differs_only_in_whitespace_or_typography("Hello", "HELLO"));
        assert!(!differs_only_in_whitespace_or_typography("cat", "canine"));
        assert!(differs_only_in_case_punctuation_whitespace_or_typography(
            "Hello, world!",
            "hello world"
        ));
        assert!(differs_only_in_case_punctuation_whitespace_or_typography(
            "word—word",
            "Word-word"
        ));
        assert!(!differs_only_in_case_punctuation_whitespace_or_typography(
            "cat", "canine"
        ));
        assert!(!differs_only_in_case_punctuation_whitespace_or_typography(
            "alpha beta",
            "alpha"
        ));

        assert!(is_single_word_typo_fix("teh", "the"));
        assert!(is_single_word_typo_fix("“teh,”", "“the,”"));
        assert!(is_single_word_typo_fix("Teh", "the"));
        assert!(!is_single_word_typo_fix("cat", "dog"));
        assert!(!is_single_word_typo_fix("cat", "canine"));
        assert!(!is_single_word_typo_fix("alpha beta", "gamma delta"));
        assert!(!is_single_word_typo_fix("", "word"));
        assert_eq!(count_words("one two, 'three'"), 3);
    }
}
